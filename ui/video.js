// Video export and "Send to After Effects" (1.2.7 video.js exportVideo/renderIntro/renderOutro/chooseShot and
// aftereffects.js send/sendDeadlock), driving the engine's VideoStudio (crates/huss-engine/src/web_video.rs)
// and the backend's encoder and After Effects commands (docs/port/services-api.md). No UI in here: the
// main UI shows the dialog, the progress and the toasts from the callbacks.
//
//   import * as video from './video.js';
//   const studio = engine.videoStudio(game === 'deadlock');
//   studio.setClips(new Uint8Array(await invoke('load_animations', { modelId })));
//   studio.autoIdle(); studio.setChosen(animIndex, poseTime);
//   const ctx = { engine, studio, settings, game, skin: { root, champion, label, anim }, hooks };
//   await video.renderVideo(ctx, { pick: true }, (p) => busy(p.text));          // the move on screen -> a file
//   const ae = await video.aeForm(ctx);                                           // the dialog's starting values
//   await video.sendToAfterEffects(ctx, ae.form, { icons: ae.icons, onStep });   // render + Footages + AE
//
// ctx.hooks (all optional, may be async):
//   applySettings(settings)  settings changed here (length, shot, outro place): the app saves them / refreshes panels
//   showBackground(settings) the outro place swap changed scene/background/spot: the app loads that map
//   previewTime()            the timeline time to show again after an export (default 0)
import { Engine, VideoStudio } from './pkg/huss_engine.js';

const invoke = (cmd, args, opts) => window.__TAURI__.core.invoke(cmd, args, opts);

/* ------------------------------------------------------------------ shots and places */

let shotList = null;
/** The camera moves (shots.js SHOTS): name -> { name, hint, duration, fov, outro }. */
export function shots() {
  if (!shotList) shotList = Object.fromEntries(VideoStudio.shots().map((s) => [s.name, s]));
  return shotList;
}

// What the intro and the outro each keep for themselves (video.js SCENE_KEYS)
const SCENE_KEYS = ['scene', 'background', 'mood', 'sun', 'turn', 'spotX', 'spotZ', 'placedOn', 'side', 'face'];
// Where the user recorded their own outro: just inside the Baron pit mouth on the classic Rift
export const OUTRO_PLACE = { scene: 'outro', background: 'map11/base', mood: 'Natural', sun: 125, turn: -165, spotX: -4590, spotZ: 9900, placedOn: 'map11/base', side: 0, face: 0 };
const placeNow = (v) => Object.fromEntries(SCENE_KEYS.map((k) => [k, v[k]]));

async function applySettings(ctx) {
  ctx.engine.setSettings(JSON.stringify(ctx.settings));
  await ctx.hooks?.applySettings?.(ctx.settings);
}

/**
 * video.js chooseShot: picks a camera move and its own length. On League the Outro keeps its own place
 * (map, spot, angle, light): moving onto it swaps that place in, moving off it swaps the intro's back.
 */
export async function chooseShot(ctx, name) {
  const v = ctx.settings.video, all = shots(), league = ctx.game !== 'deadlock';
  const shot = all[name];
  if (!shot) throw new Error('No camera move called ' + name);
  const toOutro = league && !!shot.outro, fromOutro = league && !!all[v.shot]?.outro;
  if (toOutro && !fromOutro) v.introPlace = placeNow(v);
  if (fromOutro && !toOutro) v.outroPlace = placeNow(v);
  v.shot = name; v.length = shot.duration;
  let place = null;
  if (toOutro && !fromOutro) place = v.outroPlace || OUTRO_PLACE;
  if (fromOutro && !toOutro) place = v.introPlace;
  if (place) Object.assign(v, place);
  await applySettings(ctx);
  if (place) await ctx.hooks?.showBackground?.(ctx.settings);
  ctx.studio.update();
}

/* ------------------------------------------------------------------ names and keys */

/** `<champion>_<shot>_<WxH>` in lower-case dashes (app.js exportName). */
export function exportName(ctx, w, h) {
  const clean = (t) => String(t || '').replace(/[^a-z0-9]+/gi, '-').replace(/^-|-$/g, '').toLowerCase();
  return [clean(ctx.skin?.champion || ctx.skin?.label) || 'skin', clean(ctx.settings.video.shot), `${w}x${h}`].join('_');
}

/**
 * Everything that changes the rendered frames as one short code (video.js renderKey): an export stopped
 * part way is carried on only when this is the same.
 */
export function renderKey(ctx, frames) {
  const s = JSON.stringify({ skin: ctx.skin?.root || '', model: ctx.skin?.label || '', anim: ctx.skin?.anim || '', settings: { ...ctx.settings, view: null }, frames, mods: ctx.autoEV || 0 });
  let h1 = 0xdeadbeef, h2 = 0x41c6ce57;
  for (let i = 0; i < s.length; i++) { const c = s.charCodeAt(i); h1 = Math.imul(h1 ^ c, 2654435761); h2 = Math.imul(h2 ^ c, 1597334677); }
  h1 = Math.imul(h1 ^ (h1 >>> 16), 2246822507) ^ Math.imul(h2 ^ (h2 >>> 13), 3266489909);
  h2 = Math.imul(h2 ^ (h2 >>> 16), 2246822507) ^ Math.imul(h1 ^ (h1 >>> 13), 3266489909);
  return (h2 >>> 0).toString(16) + (h1 >>> 0).toString(16);
}

/* ------------------------------------------------------------------ the export */

let exporting = false;
export const isExporting = () => exporting;

/**
 * Renders the move on screen into a video (video.js exportVideo). Resolves with the saved path, or null when it
 * was cancelled, the save dialog was closed, or it failed (onProgress gets { error }).
 *
 * opts: out      a full path (its extension must match the format; resumes a stopped run of the same export)
 *       dir      a folder: the file goes there under exportName
 *       pick     ask with the save dialog (as 1.2.7's Export video)
 *       format   'mp4' | 'mov' (transparent) | 'edit' (ProRes 422 for After Effects); default settings.video.format
 *       signal   an AbortSignal: Cancel
 * onProgress({ frame, frames, from, secondsLeft, text, fraction }) after every frame; { resumed } at the start;
 *            { done, path } / { cancelled } / { error } at the end.
 */
export async function renderVideo(ctx, opts = {}, onProgress = () => {}) {
  if (exporting) return null;
  const { engine, studio, settings } = ctx;
  const v = settings.video;
  const fmt = opts.format || v.format;
  // the transparent MOV is rendered from settings that say so (the engine leaves the map out)
  const restoreFormat = v.format;
  v.format = fmt;
  engine.setSettings(JSON.stringify(settings));
  const info = studio.update();
  const w = info.width, h = info.height, fps = info.fps, frames = info.frames;
  const name = exportName(ctx, w, h) + (fmt === 'mp4' ? '.mp4' : '.mov');
  let out = opts.out || null;
  if (!out && opts.dir) out = opts.dir.replace(/[\\/]+$/, '') + '\\' + name;
  if (!out && opts.pick) {
    out = await invoke('pick_save', { name, ext: fmt === 'mp4' ? 'mp4' : 'mov' });
    if (!out) { v.format = restoreFormat; engine.setSettings(JSON.stringify(settings)); return null; }
  }
  exporting = true;
  let id = null, result = null, began = false;
  const cancelled = () => !!opts.signal?.aborted;
  try {
    onProgress({ text: 'Starting the video', frame: 0, frames, fraction: 0 });
    const job = await invoke('video_start', { w, h, fps, format: fmt, name, key: renderKey(ctx, frames), out });
    id = job.id;
    studio.begin();
    began = true;
    // an earlier run of this same export stopped part way: its frames are kept
    const from = Math.min(frames, Math.max(0, job.resumeFrom | 0));
    if (from) onProgress({ resumed: from, frames, text: `Carrying on where the last render stopped: frame ${from + 1} of ${frames}.` });
    const t0 = performance.now();
    // one frame in flight to the encoder while the next renders (the send resolves once ffmpeg took it)
    let sending = null;
    for (let f = from; f < frames && !cancelled(); f++) {
      const raw = await studio.renderFrame(f);
      if (sending) await sending;
      sending = invoke('video_frame', raw, { headers: { 'x-id': id } });
      const left = (performance.now() - t0) / (f + 1 - from) * (frames - f - 1) / 1000;
      const eta = f - from > 4 ? ` · about ${left < 90 ? Math.ceil(left) + ' s' : Math.ceil(left / 60) + ' min'} left` : '';
      onProgress({ frame: f + 1, frames, from, secondsLeft: f - from > 4 ? left : null, fraction: (f + 1) / frames, text: `Rendering frame ${f + 1} of ${frames}${eta}` });
      await new Promise((r) => setTimeout(r, 0)); // lets Cancel and the window breathe
    }
    if (sending) await sending;
    const stop = cancelled();
    const done = await invoke('video_end', { id, cancel: stop });
    id = null;
    if (done.cancelled) onProgress({ cancelled: true, text: 'Export cancelled.' });
    else { result = done.path; onProgress({ done: true, path: done.path, frames: done.frames, resumedFrom: done.resumedFrom, text: 'Saved ' + done.path }); }
  } catch (err) {
    const msg = String(err?.message || err);
    onProgress({ error: msg, text: 'Video export failed: ' + msg });
    if (id) invoke('video_end', { id, cancel: true }).catch(() => {});
  } finally {
    if (began) studio.end();
    v.format = restoreFormat;
    engine.setSettings(JSON.stringify(settings));
    studio.update();
    studio.setFrame(Math.min(Number(await ctx.hooks?.previewTime?.()) || 0, settings.video.length));
    exporting = false;
  }
  return result;
}

/** Renders the move on screen into `out` for `seconds` (the move stretches); the length is put back. */
export async function renderIntro(ctx, out, format, seconds, onProgress, signal) {
  const v = ctx.settings.video, wasLength = v.length;
  if (seconds > 0) v.length = seconds;
  await applySettings(ctx);
  try { return await renderVideo(ctx, { out, format, signal }, onProgress); }
  finally { v.length = wasLength; await applySettings(ctx); ctx.studio.update(); }
}

/** Renders the outro (the character idling at the outro's own place) into `out`; the move and place are put back. */
export async function renderOutro(ctx, out, format, seconds, onProgress, signal) {
  const v = ctx.settings.video, was = v.shot, wasLength = v.length;
  await chooseShot(ctx, 'Outro');
  if (seconds > 0) v.length = seconds;
  await applySettings(ctx);
  try { return await renderVideo(ctx, { out, format, signal }, onProgress); }
  finally {
    if (was !== 'Outro') await chooseShot(ctx, was);
    v.length = wasLength;
    await applySettings(ctx);
    ctx.studio.update();
  }
}

/* ------------------------------------------------------------------ After Effects: the form */

/** "Ezreal Gojo v1.0.0 by x.fantome" -> "Ezreal Gojo" (app.js skinTitle). */
export function skinTitle(path) {
  let t = String(path).split(/[\\/]/).filter(Boolean).pop().replace(/\.(modpkg|fantome|zip|client|wad)$/i, '');
  t = t.replace(/[-_]+/g, ' ').replace(/\s+by\s+.*$/i, '').replace(/\bv?\d+(\.\d+)+\b/gi, '').replace(/\b(main|final)\s*$/i, '').replace(/\s+/g, ' ').trim();
  return t.replace(/\b[a-z]/g, (c) => c.toUpperCase()) || 'Skin';
}

/** "Rimuru Tempest Talon" -> "Rimuru Tempest": the champion's whole name comes out of the skin name. */
export function withoutChampion(skin, champ) {
  const c = String(champ || '').trim();
  const s = String(skin || '').trim().replace(/\s+/g, ' ');
  if (!c) return s;
  const esc = c.replace(/[.*+?^${}()|[\]\\]/g, '\\$&').replace(/\s+/g, '\\s+');
  const kept = s.replace(new RegExp('(^|\\s)' + esc + '(?=\\s|$)', 'gi'), ' ').replace(/\s+/g, ' ').trim();
  return kept || s;
}

/** The folder and the project carry both: "Rimuru Tempest Talon", "Lawliet Pocket". */
export function fullName(form, game) {
  return [String(form.skin || '').trim(), String((game === 'deadlock' ? form.hero : form.champion) || '').trim()].filter(Boolean).join(' ') || 'Skin';
}

let champions = null;
/** Every champion of the installed game: [{ id: 'monkeyking', name: 'Wukong' }]. */
export async function loadChampions() {
  if (champions) return champions;
  try { champions = (await invoke('champions')).champions || []; } catch { champions = []; }
  return champions;
}
const nameOf = (id) => champions?.find((c) => c.id === id)?.name || (id ? id.charAt(0).toUpperCase() + id.slice(1) : '');

/**
 * Accent suggestions from the skin (aftereffects.js skinColours): a 160x200 render of the character, the
 * strongest hues as colours bright enough for titles. ctx.colourRender() may give its own { width, height, pixels }.
 */
export async function skinColours(ctx) {
  const img = ctx.colourRender ? await ctx.colourRender() : await ctx.engine.renderThumb(160, 200, 2);
  if (!img) return [];
  try { return await invoke('thumb_accent_swatches', img.pixels, { headers: { 'x-width': String(img.width), 'x-height': String(img.height) } }); } catch { return []; }
}

const fromBase64 = (b64) => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
/**
 * Ability icons (aftereffects.js loadIcons): League's own for the chosen champion and the skin's custom ones
 * for its champion, as { league: { Q: { png, url } ... }, skin: { ... } } (P = passive).
 */
export async function loadAbilityIcons(champId, skinChampion) {
  const sets = { league: {}, skin: {} };
  if (!champId) return sets;
  try {
    const r = await invoke('ability_icons', { c: champId, sc: skinChampion || champId });
    for (const k of ['league', 'skin']) {
      for (const [slot, ic] of Object.entries(r[k] || {})) {
        try {
          const png = Engine.encodePng(fromBase64(ic.rgba), ic.width, ic.height);
          sets[k][slot] = { png, url: URL.createObjectURL(new Blob([png], { type: 'image/png' })), name: ic.name };
        } catch { /* that one stays empty */ }
      }
    }
  } catch { /* no icons: After Effects downloads them by name */ }
  return sets;
}
/** The icon set the form asks for: the skin's own when chosen and there are any, else League's. */
export const chosenIcons = (form, sets) => (form.icons === 'skin' && Object.keys(sets.skin).length ? sets.skin : sets.league);

const CREDIT_KEY = 'ae.credit';
const formKey = (root) => 'ae.' + root;

/**
 * The dialog's starting values for this skin (aftereffects.js open): names from the skin, the saved form of this
 * skin, the credit kept for every skin, accent from the skin's colours, the intro length from the move.
 * → { form, suggestions, icons: { league, skin } }
 */
export async function aeForm(ctx) {
  const game = ctx.game === 'deadlock' ? 'deadlock' : 'league';
  const root = ctx.skin?.root || '';
  const form = { champion: '', champId: '', skin: '', accent: '#e2c89e', text: '#ffffff', icons: 'league', intro: true, introSeconds: 0, outro: true, outroSeconds: 5, hero: '', credit: '', gameplay: '' };
  let saved = null;
  try { saved = await invoke('settings_get', { key: formKey(root) }); } catch { /* none */ }
  let credit = '';
  try { credit = (await invoke('settings_get', { key: CREDIT_KEY })) || ''; } catch { /* none */ }
  const suggestions = await skinColours(ctx);
  let icons = { league: {}, skin: {} };
  if (game === 'deadlock') {
    const hero = ctx.skin?.label || '';
    Object.assign(form, { hero, skin: withoutChampion(skinTitle(root), hero), gameplay: '', intro: true, introSeconds: 0, credit: credit || form.credit });
    form.accent = suggestions[0] || '#0b3bff';
    if (saved) Object.assign(form, { hero: saved.hero || form.hero, skin: saved.skin || form.skin, accent: saved.accent || form.accent, gameplay: saved.gameplay || '', introSeconds: saved.introSeconds || 0, intro: saved.intro !== false });
    if (!(form.introSeconds > 0)) form.introSeconds = 2.5; // the template's start clip
    return { form, suggestions, icons };
  }
  const champ = String(ctx.skin?.champion || '').toLowerCase();
  await loadChampions();
  Object.assign(form, { champId: champ, champion: nameOf(champ), skin: withoutChampion(withoutChampion(skinTitle(root), champ), nameOf(champ)), text: '#ffffff', icons: 'league' });
  form.accent = suggestions[0] || '#e2c89e';
  if (saved) { Object.assign(form, saved); if (!form.champId) form.champId = champ; form.champion = nameOf(form.champId) || form.champion; form.skin = withoutChampion(form.skin, form.champion); }
  icons = await loadAbilityIcons(form.champId, champ || form.champId);
  if (!form.credit) form.credit = credit;
  // the intro length starts at the camera move's own length
  if (!(form.introSeconds > 0)) form.introSeconds = Math.min(20, Math.max(2, Math.round(ctx.settings.video.length * 2) / 2));
  return { form, suggestions, icons };
}

/**
 * What would stop the send, or what it will do (aftereffects.js localChecks + the app's checks, which 1.2.7 ran
 * every 3 s while the dialog was open): [{ level: 'stop'|'warn'|'info', text }], stops first.
 */
export async function aeChecks(ctx, form) {
  const deadlock = ctx.game === 'deadlock';
  const out = [];
  const who = deadlock ? form.hero : form.champion;
  if (!String(who || '').trim() || !String(form.skin || '').trim()) out.push({ level: 'stop', text: `Fill in the ${deadlock ? 'hero' : 'champion'} and the skin name.` });
  if (!String(form.credit || '').trim()) out.push({ level: 'warn', text: 'Made by is empty, so the outro credit keeps the name that is in the template.' });
  try { out.push(...((await invoke('ae_check', { game: deadlock ? 'deadlock' : 'league', skin: fullName(form, ctx.game) })) || [])); } catch { /* none from the app */ }
  const order = { stop: 0, warn: 1, info: 2 };
  return out.sort((a, b) => order[a.level] - order[b.level]);
}

/** The Deadlock gameplay recording: a video file picked on disk, or null. */
export const pickGameplay = () => invoke('pick_clip');

/* ------------------------------------------------------------------ After Effects: the send */

const writeAe = (name, bytes) => invoke('ae_write', bytes, { headers: { 'x-name': encodeURIComponent(name) } });
const writeJson = (name, obj) => writeAe(name, new TextEncoder().encode(JSON.stringify(obj, null, 2)));

/**
 * "Render and send" (aftereffects.js send / sendDeadlock). Renders the intro (and on League the outro) into
 * Footages\<Skin Champion>\Videos, writes the ability icons and SkinShot\skinshot.json, then asks After Effects to
 * load it and waits for its answer.
 * onStep({ step, text, level?, progress?, folder? }): step is 'check' | 'render-intro' | 'render-outro' | 'icons' |
 *   'json' | 'send' | 'wait' | 'done' | 'saved' (AE not run) | 'error' | 'cancelled'.
 * opts.icons: the sets from aeForm (League); opts.signal: Cancel for the renders.
 * Resolves with { ok, folder, ran?, message? }.
 */
export async function sendToAfterEffects(ctx, form, { icons = { league: {}, skin: {} }, onStep = () => {}, signal } = {}) {
  const deadlock = ctx.game === 'deadlock', game = deadlock ? 'deadlock' : 'league';
  const fail = (text) => { onStep({ step: 'error', level: 'error', text }); return { ok: false, message: text }; };
  for (const k of ['champion', 'skin', 'hero', 'credit']) form[k] = String(form[k] || '').trim();
  if (deadlock ? !form.hero || !form.skin : !form.champion || !form.skin) return fail(`Fill in the ${deadlock ? 'hero' : 'champion'} and the skin name first.`);
  onStep({ step: 'check', text: 'Checking' });
  const stop = (await aeChecks(ctx, form)).find((c) => c.level === 'stop');
  if (stop) return fail(stop.text);
  try {
    await invoke('settings_set', { key: formKey(ctx.skin?.root || ''), value: form });
    if (form.credit) await invoke('settings_set', { key: CREDIT_KEY, value: form.credit });
  } catch { /* not kept */ }
  const info = await invoke('ae_info', { game });
  if (!info.ready) return fail(deadlock ? 'The Deadlock template was not found: ' + info.project : 'The Spotlight project folder or the Ability Bar script was not found.');
  let dir;
  try { dir = await invoke('ae_prepare', { skin: fullName(form, ctx.game), game }); } catch (err) { return fail(String(err?.message || err)); }
  // ProRes 422 unless the user chose a transparent MOV: After Effects previews it far more lightly than MP4
  const fmt = ctx.settings.video.format === 'mov' ? 'mov' : 'edit';
  const progress = (step) => (p) => onStep({ step, text: p.text, progress: p, level: p.error ? 'error' : undefined });
  let file = null, outro = null;
  if (deadlock) {
    if (form.intro) {
      file = await renderIntro(ctx, dir + '\\Videos\\Intro.mov', fmt, Number(form.introSeconds) || 2.5, progress('render-intro'), signal);
      if (!file) return { ok: false, folder: dir, message: 'The intro was not rendered.' };
    }
  } else {
    const onOutro = ctx.settings.video.shot === 'Outro';
    if (form.intro && !onOutro) {
      file = await renderIntro(ctx, dir + '\\Videos\\Intro.mov', fmt, Number(form.introSeconds) || 0, progress('render-intro'), signal);
      if (!file) return { ok: false, folder: dir, message: 'The intro was not rendered.' };
    }
    if (form.outro || onOutro) {
      outro = await renderOutro(ctx, dir + '\\Videos\\Outro.mov', fmt, Number(form.outroSeconds) || 5, progress('render-outro'), signal);
      if (!outro) return { ok: false, folder: dir, message: 'The outro was not rendered.' };
    }
  }
  try {
    let data;
    if (deadlock) {
      data = {
        app: 'SkinShot Studio', version: 2, game: 'deadlock', created: new Date().toISOString(),
        hero: form.hero, skin: form.skin, name: fullName(form, ctx.game), credit: form.credit, accent: form.accent,
        video: file ? 'Videos/Intro.mov' : '', gameplay: form.gameplay || '',
      };
    } else {
      onStep({ step: 'icons', text: 'Writing the ability icons' });
      const have = [];
      const set = chosenIcons(form, icons);
      for (const k of ['Q', 'W', 'E', 'R', 'P']) if (set[k]) { await writeAe('Icons/' + (k === 'P' ? 'Passive' : k) + '.png', set[k].png); have.push(k); }
      // paths are relative to the skin folder
      data = {
        app: 'SkinShot Studio', version: 2, created: new Date().toISOString(),
        champion: form.champion, skin: form.skin, name: fullName(form, ctx.game), accent: form.accent, text: form.text, credit: form.credit || '',
        video: file ? 'Videos/Intro.mov' : '', outro: outro ? 'Videos/Outro.mov' : '', iconFolder: 'Icons', icons: have,
      };
    }
    onStep({ step: 'json', text: 'Writing skinshot.json' });
    await writeJson('SkinShot/skinshot.json', data);
    onStep({ step: 'send', text: 'Sending to After Effects' });
    const r = await invoke('ae_send');
    if (!r.ran) {
      const text = r.exe ? 'Saved in Footages.' : 'Saved in Footages. After Effects was not found on this PC.';
      onStep({ step: 'saved', text, folder: r.folder });
      return { ok: true, ran: false, folder: r.folder };
    }
    onStep({ step: 'wait', text: r.started ? `Starting After Effects and opening the ${deadlock ? 'Deadlock' : 'Spotlight'} project…` : 'Loading it into After Effects…', folder: r.folder });
    const res = await waitForAfterEffects(r.started ? 300 : 120);
    const name = fullName(form, ctx.game);
    if (res.ok) onStep({ step: 'done', text: `After Effects is updated and saved as ${name}.aep.`, folder: r.folder });
    else onStep({ step: res.timeout ? 'wait' : 'error', level: res.timeout ? undefined : 'error', text: res.timeout ? 'After Effects has not answered yet. It may still be starting; check it there.' : 'After Effects could not finish: ' + String(res.message || '').split('\n')[0], folder: r.folder });
    return { ok: !!res.ok, ran: true, folder: r.folder, message: res.message };
  } catch (err) {
    return fail('Could not finish: ' + (err?.message || err));
  }
}

/** Polls After Effects' small log every 1.5 s: { ok, message } when it is done, { timeout: true } after `seconds`. */
export async function waitForAfterEffects(seconds) {
  const until = Date.now() + seconds * 1000;
  while (Date.now() < until) {
    await new Promise((res) => setTimeout(res, 1500));
    const r = await invoke('ae_result');
    if (r.done) return { ok: !!r.ok, message: r.message || '' };
  }
  return { ok: false, timeout: true };
}

/** Opens the skin's Footages folder (the toasts' "Show folder"). */
export const showAeFolder = () => invoke('ae_show');
