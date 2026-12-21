// The video studio (1.2.7 video.js) and "Send to After Effects" (aftereffects.js), on the engine's video API
// (crates/huss-engine/src/web_video.rs) and the backend's encoder and After Effects commands
// (docs/port/services-api.md).
//
// Page entry: mountVideo(ctx, { motion, shotLeft, shotRight, exportBar }) builds the Animation panel, the Camera path
// tiles and settings, the export bar and the After Effects dialog, and sets ctx.video = { enter, leave, exportVideo,
// sendToAfterEffects, setFrame }, ctx.videoTimeline, ctx.videoSize, ctx.tickVideo, ctx.videoPlaying, ctx.videoMoving.
//
// Also usable without the panels (W1/W4/tests), with W3's ctx (ui/app/core.js):
//   renderVideo(ctx, { out?, dir?, pick?, format?, signal? }, onProgress) → saved path | null
//   renderIntro / renderOutro(ctx, out, format, seconds, onProgress, signal)
//   chooseShot(ctx, name)                       the camera move, with the League outro's own place swapped in/out
//   aeForm(ctx) → { form, suggestions, icons }  the After Effects dialog's starting values
//   aeChecks(ctx, form) → [{ level, text }]
//   sendToAfterEffects(ctx, form, { icons, onStep, signal }) → { ok, folder, ran?, message? }
//
// The map behind the character (scene, background, mood, spot) belongs to ui/scene.js (W1): this module only changes
// settings.video's place keys for the outro, then calls ctx.scene?.showBackground?.() (and ctx.changed() when it is
// the user's own pick, which emits 'settings').

import { icon } from './app/icons.js';

const V = (ctx) => ctx.settings.video;
const deadlockOf = (ctx) => ctx.state.game === 'deadlock';

/* ------------------------------------------------------------------ shots and places */

let shotList = null;
/** The camera moves (shots.js SHOTS): name -> { name, hint, duration, fov, outro }. */
export function shots(ctx) {
  if (!shotList) shotList = Object.fromEntries(ctx.Engine.videoShots().map((s) => [s.name, s]));
  return shotList;
}
/** One line under each camera move tile (video.js MOVE_INFO). */
const MOVE_INFO = {
  'Hero rise': 'Rises from the ground', 'Push in': 'Moves in to waist-up', 'Pull back': 'Face out to full body',
  'Orbit': 'Half circle around', 'Low sweep': 'Low arc to the front', 'Crane down': 'Drops to eye level',
  'Outro': 'Still, standing in idle',
};

// What the intro and the outro each keep for themselves (video.js SCENE_KEYS)
const SCENE_KEYS = ['scene', 'background', 'mood', 'sun', 'turn', 'spotX', 'spotZ', 'placedOn', 'side', 'face'];
// Where the user recorded their own outro: just inside the Baron pit mouth on the classic Rift
export const OUTRO_PLACE = { scene: 'outro', background: 'map11/base', mood: 'Natural', sun: 125, turn: -165, spotX: -4590, spotZ: 9900, placedOn: 'map11/base', side: 0, face: 0 };
const placeNow = (v) => Object.fromEntries(SCENE_KEYS.map((k) => [k, v[k]]));
const isOutro = (ctx) => !!shots(ctx)[V(ctx).shot]?.outro;

/** Settings changed only for a render (length, format, outro): to the engine, not saved, no undo. */
const pushQuiet = (ctx) => ctx.engine.setSettings(JSON.stringify(ctx.settings));

/**
 * video.js chooseShot: picks a camera move and its own length. On League the Outro keeps its own place (map, spot,
 * angle, light): moving onto it swaps that place in, moving off it swaps the intro's back. `quiet`: for a render.
 */
export async function chooseShot(ctx, name, quiet = false) {
  const v = V(ctx), all = shots(ctx), league = !deadlockOf(ctx);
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
  if (quiet) pushQuiet(ctx); else ctx.changed();
  if (place) await ctx.scene?.showBackground?.();
  if (ctx.engine.videoOn()) ctx.engine.videoUpdate();
}

/* ------------------------------------------------------------------ names and keys */

const clean = (t) => String(t || '').replace(/[^a-z0-9]+/gi, '-').replace(/^-|-$/g, '').toLowerCase();
/** `<champion>_<shot>_<WxH>` (app.js exportName). */
export function exportName(ctx, w, h) {
  return [clean(ctx.state.modelLabel) || 'skin', clean(V(ctx).shot), `${w}x${h}`].join('_');
}
const animName = (ctx) => (ctx.state.clipIndex >= 0 ? ctx.state.clips[ctx.state.clipIndex]?.name || '' : '');

/** Everything that changes the frames as one short code (video.js renderKey): only the same export resumes. */
export function renderKey(ctx, frames) {
  const s = JSON.stringify({ skin: ctx.state.root || '', model: ctx.state.modelLabel || '', anim: animName(ctx), settings: { ...ctx.settings, view: null }, frames, mods: ctx.state.autoEV || 0 });
  let h1 = 0xdeadbeef, h2 = 0x41c6ce57;
  for (let i = 0; i < s.length; i++) { const c = s.charCodeAt(i); h1 = Math.imul(h1 ^ c, 2654435761); h2 = Math.imul(h2 ^ c, 1597334677); }
  h1 = Math.imul(h1 ^ (h1 >>> 16), 2246822507) ^ Math.imul(h2 ^ (h2 >>> 13), 3266489909);
  h2 = Math.imul(h2 ^ (h2 >>> 16), 2246822507) ^ Math.imul(h1 ^ (h1 >>> 13), 3266489909);
  return (h2 >>> 0).toString(16) + (h1 >>> 0).toString(16);
}

/* ------------------------------------------------------------------ the studio */

const st = { time: 0, playing: false, exporting: false, abort: null, shown: null }; // shown: the frame an export is at

function ensureOn(ctx) {
  if (!ctx.engine.videoOn()) ctx.engine.videoEnter(deadlockOf(ctx));
}
function setFrame(ctx, t) {
  st.time = Math.min(Math.max(t, 0), Math.max(0.5, V(ctx).length));
  ensureOn(ctx);
  ctx.engine.videoSetFrame(st.time);
  ctx.syncTimeline?.();
}

/* ------------------------------------------------------------------ the export */

/** Yields to the page (clicks, Cancel) without setTimeout's 4 ms clamp. */
const yieldNow = () => new Promise((r) => { const c = new MessageChannel(); c.port1.onmessage = () => r(); c.port2.postMessage(0); });

/**
 * Two WebView2 shared buffers of `bytes` for export `id` (src-tauri framebuf.rs), as Uint8Arrays; null when the
 * webview cannot share memory (then frames go as the invoke body).
 */
async function sharedSlots(ctx, id, bytes, count = 2) {
  const wv = window.chrome?.webview;
  if (!wv?.addEventListener) return null;
  const slots = new Array(count).fill(null);
  let on = null;
  const got = new Promise((resolve) => {
    on = (e) => {
      const d = e.additionalData;
      if (d?.huss !== 'frame' || d.id !== id) return;
      slots[d.slot] = new Uint8Array(e.getBuffer());
      if (slots.every(Boolean)) resolve(slots);
    };
    wv.addEventListener('sharedbufferreceived', on);
    setTimeout(() => resolve(null), 5000);
  });
  try {
    await ctx.invoke('video_shared', { id, bytes, slots: count });
    const r = await got;
    if (!r) ctx.invoke('video_shared_release').catch(() => {});
    return r;
  } catch (err) {
    console.info('shared frame buffers unavailable:', err);
    return null;
  } finally { wv.removeEventListener('sharedbufferreceived', on); }
}

/**
 * Renders the move on screen into a video (video.js exportVideo). Resolves with the saved path, or null when it was
 * cancelled, the save dialog was closed, or it failed (onProgress then gets { error }).
 * opts: out (a full path: resumes a stopped run of the same export), dir (a folder; the file goes there under
 *       exportName), pick (ask with the save dialog), format ('mp4' | 'mov' transparent | 'edit' ProRes 422),
 *       signal (AbortSignal: Cancel).
 * onProgress({ frame, frames, from, secondsLeft, fraction, text }) per frame; { resumed } at the start;
 *            { done, path } / { cancelled } / { error } at the end.
 */
export async function renderVideo(ctx, opts = {}, onProgress = () => {}) {
  if (st.exporting) return null;
  const v = V(ctx), engine = ctx.engine;
  const fmt = opts.format || v.format;
  const formatWas = v.format;
  v.format = fmt; // a transparent MOV leaves the map out (the engine reads it from the settings)
  pushQuiet(ctx);
  ensureOn(ctx);
  const { width: w, height: h, fps, frames } = engine.videoUpdate();
  const name = exportName(ctx, w, h) + (fmt === 'mp4' ? '.mp4' : '.mov');
  let out = opts.out || null;
  if (!out && opts.dir) out = opts.dir.replace(/[\\/]+$/, '') + '\\' + name;
  if (!out && opts.pick) {
    out = await ctx.invoke('pick_save', { name, ext: fmt === 'mp4' ? 'mp4' : 'mov' });
    if (!out) { v.format = formatWas; pushQuiet(ctx); return null; }
  }
  st.exporting = true; st.playing = false;
  ctx.state.exporting = true;
  let id = null, result = null, began = false, shared = null, sending = null;
  const cancelled = () => !!opts.signal?.aborted;
  try {
    onProgress({ text: 'Starting the video', frame: 0, frames, fraction: 0 });
    const job = await ctx.invoke('video_start', { w, h, fps, format: fmt, name, key: renderKey(ctx, frames), out });
    id = job.id;
    engine.videoBegin();
    began = true;
    // an earlier run of this same export stopped part way (the app or the PC went down): its frames are kept
    const from = Math.min(frames, Math.max(0, job.resumeFrom | 0));
    if (from) onProgress({ resumed: from, frames, text: `Carrying on where the last render stopped: frame ${from + 1} of ${frames}.` });
    const t0 = performance.now();
    // Frames go to the encoder through two shared buffers when WebView2 has them (an 8 MB frame through the invoke
    // body took ~100 ms); otherwise as the invoke body. Either way one frame is in flight to the encoder while the
    // next renders, and the sends stay in order (a send resolves once ffmpeg took the frame).
    shared = await sharedSlots(ctx, id, w * h * 4);
    sending = null;
    const free = [null, null];
    for (let f = from; f < frames && !cancelled(); f++) {
      if (shared) {
        const k = f % shared.length;
        if (free[k]) await free[k];
        await engine.videoRenderFrameInto(f, shared[k]);
        const prev = sending;
        sending = free[k] = (async () => { if (prev) await prev; await ctx.invoke('video_frame_slot', { id, slot: k }); })();
      } else {
        const raw = await engine.videoRenderFrame(f);
        if (sending) await sending;
        sending = ctx.invoke('video_frame', raw, { headers: { 'x-id': id } });
      }
      const left = (performance.now() - t0) / (f + 1 - from) * (frames - f - 1) / 1000;
      const eta = f - from > 4 ? ` · about ${left < 90 ? Math.ceil(left) + ' s' : Math.ceil(left / 60) + ' min'} left` : '';
      st.shown = (f + 1) / fps;
      ctx.syncTimeline?.();
      onProgress({ frame: f + 1, frames, from, secondsLeft: f - from > 4 ? left : null, fraction: (f + 1) / frames, text: `Rendering frame ${f + 1} of ${frames}${eta}` });
      await yieldNow(); // lets Cancel work
    }
    if (!cancelled()) onProgress({ text: 'Finishing the video', fraction: 1 });
    if (sending) await sending;
    const done = await ctx.invoke('video_end', { id, cancel: cancelled() });
    id = null;
    if (done.cancelled) onProgress({ cancelled: true, text: 'Export cancelled.' });
    else { result = done.path; ctx.state.lastExport = done.path; onProgress({ done: true, path: done.path, frames: done.frames, resumedFrom: done.resumedFrom, text: 'Saved ' + done.path }); }
  } catch (err) {
    const msg = String(err?.message || err);
    console.error(err);
    onProgress({ error: msg, text: 'Video export failed: ' + msg });
    if (id) ctx.invoke('video_end', { id, cancel: true }).catch(() => {});
  } finally {
    if (shared) { await Promise.allSettled([sending]); ctx.invoke('video_shared_release').catch(() => {}); }
    if (began) engine.videoEnd();
    v.format = formatWas;
    pushQuiet(ctx);
    engine.videoUpdate();
    st.exporting = false;
    st.shown = null;
    ctx.state.exporting = false;
    setFrame(ctx, st.time);
  }
  return result;
}

/** Renders the move on screen into `out` for `seconds` (the move stretches to fit); the length is put back. */
export async function renderIntro(ctx, out, format, seconds, onProgress, signal) {
  const v = V(ctx), wasLength = v.length;
  if (seconds > 0) v.length = seconds;
  pushQuiet(ctx);
  try { return await renderVideo(ctx, { out, format, signal }, onProgress); }
  finally { v.length = wasLength; pushQuiet(ctx); if (ctx.engine.videoOn()) { ctx.engine.videoUpdate(); setFrame(ctx, st.time); } }
}

/** Renders the outro (the character idling at the outro's own place) into `out`; the move and place are put back. */
export async function renderOutro(ctx, out, format, seconds, onProgress, signal) {
  const v = V(ctx), was = v.shot, wasLength = v.length;
  if (was !== 'Outro') onProgress?.({ text: 'Getting the outro ready' });
  await chooseShot(ctx, 'Outro', true);
  if (seconds > 0) v.length = seconds;
  pushQuiet(ctx);
  try { return await renderVideo(ctx, { out, format, signal }, onProgress); }
  finally {
    if (was !== 'Outro') { onProgress?.({ text: 'Putting your scene back' }); await chooseShot(ctx, was, true); }
    v.length = wasLength;
    pushQuiet(ctx);
    if (ctx.engine.videoOn()) { ctx.engine.videoUpdate(); setFrame(ctx, st.time); }
  }
}

/* ------------------------------------------------------------------ After Effects: the form */

/** "Ezreal Gojo v1.0.0 by x.fantome" -> "Ezreal Gojo" (app.js skinTitle). */
export function skinTitle(path) {
  let t = String(path || '').split(/[\\/]/).filter(Boolean).pop() || '';
  t = t.replace(/\.(modpkg|fantome|zip|client|wad|vpk)$/i, '');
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
export function fullName(form, deadlock) {
  return [String(form.skin || '').trim(), String((deadlock ? form.hero : form.champion) || '').trim()].filter(Boolean).join(' ') || 'Skin';
}

let champions = null;
/** Every champion of the installed game: [{ id: 'monkeyking', name: 'Wukong' }]. */
export async function loadChampions(ctx) {
  if (champions) return champions;
  try { champions = (await ctx.invoke('champions')).champions || []; } catch { champions = []; }
  return champions;
}
const nameOf = (id) => champions?.find((c) => c.id === id)?.name || (id ? id.charAt(0).toUpperCase() + id.slice(1) : '');
/** The model's champion id ("Ezreal" -> "ezreal"; the champion list's own id when the name matches one). */
function championId(ctx) {
  const label = String(ctx.state.modelLabel || '');
  const hit = champions?.find((c) => c.name.toLowerCase() === label.toLowerCase());
  return hit ? hit.id : label.toLowerCase().replace(/[^a-z0-9]/g, '');
}

/**
 * Accent suggestions from a 160x200 render of the character, waist up from the picture camera's direction
 * (aftereffects.js skinColours with app.js previewView; thumb.rs does the maths).
 */
export async function skinColours(ctx) {
  const img = await Promise.resolve().then(() => ctx.engine.renderPreview(ctx.engine.getSettings(), 160, 200, 2, undefined, undefined)).catch(() => null);
  if (!img) return [];
  try { return await ctx.invoke('thumb_accent_swatches', img.pixels, { headers: { 'x-width': String(img.width), 'x-height': String(img.height) } }); } catch { return []; }
}

const fromBase64 = (b64) => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
/** Ability icons: League's own for the chosen champion, the skin's custom ones for its champion. P = passive. */
export async function loadAbilityIcons(ctx, champId, skinChampion) {
  const sets = { league: {}, skin: {} };
  if (!champId) return sets;
  try {
    const r = await ctx.invoke('ability_icons', { c: champId, sc: skinChampion || champId });
    for (const k of ['league', 'skin']) {
      for (const [slot, ic] of Object.entries(r[k] || {})) {
        try {
          const png = ctx.Engine.encodePng(fromBase64(ic.rgba), ic.width, ic.height);
          sets[k][slot] = { png, url: URL.createObjectURL(new Blob([png], { type: 'image/png' })), name: ic.name };
        } catch { /* that one stays empty */ }
      }
    }
  } catch { /* no icons: After Effects downloads them by name */ }
  return sets;
}
/** The set the form asks for: the skin's own when chosen and there are any, else League's. */
export const chosenIcons = (form, sets) => (form.icons === 'skin' && Object.keys(sets.skin).length ? sets.skin : sets.league);

const CREDIT_KEY = 'ae.credit';
const formKey = (ctx) => 'ae.' + (ctx.state.root || '');

/** The dialog's starting values (aftereffects.js open). → { form, suggestions, icons: { league, skin } } */
export async function aeForm(ctx) {
  const deadlock = deadlockOf(ctx), root = ctx.state.root || '';
  const form = { champion: '', champId: '', skin: '', accent: '#e2c89e', text: '#ffffff', icons: 'league', intro: true, introSeconds: 0, outro: true, outroSeconds: 5, hero: '', credit: '', gameplay: '' };
  const saved = await ctx.invoke('settings_get', { key: formKey(ctx) }).catch(() => null);
  const credit = (await ctx.invoke('settings_get', { key: CREDIT_KEY }).catch(() => null)) || '';
  const suggestions = await skinColours(ctx);
  let icons = { league: {}, skin: {} };
  if (deadlock) {
    const hero = ctx.state.modelLabel || '';
    Object.assign(form, { hero, skin: withoutChampion(skinTitle(root), hero), credit });
    form.accent = suggestions[0] || '#0b3bff';
    if (saved) Object.assign(form, { hero: saved.hero || form.hero, skin: saved.skin || form.skin, accent: saved.accent || form.accent, gameplay: saved.gameplay || '', introSeconds: saved.introSeconds || 0, intro: saved.intro !== false });
    if (!(form.introSeconds > 0)) form.introSeconds = 2.5; // the template's start clip
    return { form, suggestions, icons };
  }
  await loadChampions(ctx);
  const champ = championId(ctx);
  Object.assign(form, { champId: champ, champion: nameOf(champ), skin: withoutChampion(withoutChampion(skinTitle(root), champ), nameOf(champ)), text: '#ffffff', icons: 'league' });
  form.accent = suggestions[0] || '#e2c89e';
  if (saved) { Object.assign(form, saved); if (!form.champId) form.champId = champ; form.champion = nameOf(form.champId) || form.champion; form.skin = withoutChampion(form.skin, form.champion); }
  icons = await loadAbilityIcons(ctx, form.champId, champ || form.champId);
  if (!form.credit) form.credit = credit;
  // the intro length starts at the camera move's own length
  if (!(form.introSeconds > 0)) form.introSeconds = Math.min(20, Math.max(2, Math.round(V(ctx).length * 2) / 2));
  return { form, suggestions, icons };
}

/** The form's own checks and the app's (files, disk, After Effects): [{ level: 'stop'|'warn'|'info', text }], stops first. */
export async function aeChecks(ctx, form) {
  const deadlock = deadlockOf(ctx), out = [];
  const who = deadlock ? form.hero : form.champion;
  if (!String(who || '').trim() || !String(form.skin || '').trim()) out.push({ level: 'stop', text: `Fill in the ${deadlock ? 'hero' : 'champion'} and the skin name.` });
  if (!String(form.credit || '').trim()) out.push({ level: 'warn', text: 'Made by is empty, so the outro credit keeps the name that is in the template.' });
  try { out.push(...((await ctx.invoke('ae_check', { game: deadlock ? 'deadlock' : 'league', skin: fullName(form, deadlock) })) || [])); } catch { /* none from the app */ }
  const order = { stop: 0, warn: 1, info: 2 };
  return out.sort((a, b) => order[a.level] - order[b.level]);
}

/* ------------------------------------------------------------------ After Effects: the send */

const writeAe = (ctx, name, bytes) => ctx.invoke('ae_write', bytes, { headers: { 'x-name': encodeURIComponent(name) } });

/**
 * "Render and send" (aftereffects.js send / sendDeadlock): renders the intro (League: and the outro) into
 * Footages\<Skin Champion>\Videos, writes Icons\*.png (League) and SkinShot\skinshot.json, asks After Effects to load
 * it (ae_send) and waits for its answer (ae_result).
 * onStep({ step, text, level?, progress?, folder? }): 'check' | 'render-intro' | 'render-outro' | 'icons' | 'json' |
 *   'send' | 'wait' | 'done' | 'saved' (After Effects not run) | 'error'.
 */
export async function sendToAfterEffects(ctx, form, { icons = { league: {}, skin: {} }, onStep = () => {}, signal } = {}) {
  const deadlock = deadlockOf(ctx), game = deadlock ? 'deadlock' : 'league';
  const fail = (text, folder) => { onStep({ step: 'error', level: 'error', text, folder }); return { ok: false, folder, message: text }; };
  for (const k of ['champion', 'skin', 'hero', 'credit']) form[k] = String(form[k] || '').trim();
  if (deadlock ? !form.hero || !form.skin : !form.champion || !form.skin) return fail(`Fill in the ${deadlock ? 'hero' : 'champion'} and the skin name first.`);
  onStep({ step: 'check', text: 'Checking' });
  const stop = (await aeChecks(ctx, form)).find((c) => c.level === 'stop');
  if (stop) return fail(stop.text);
  try {
    await ctx.invoke('settings_set', { key: formKey(ctx), value: form });
    if (form.credit) await ctx.invoke('settings_set', { key: CREDIT_KEY, value: form.credit });
  } catch { /* not kept */ }
  const info = await ctx.invoke('ae_info', { game });
  if (!info.ready) return fail(deadlock ? 'The Deadlock template was not found: ' + info.project : 'The Spotlight project folder or the Ability Bar script was not found.');
  let dir;
  try { dir = await ctx.invoke('ae_prepare', { skin: fullName(form, deadlock), game }); } catch (err) { return fail(String(err?.message || err)); }
  // ProRes 422 unless the user chose a transparent MOV: After Effects previews it far more lightly than MP4
  const fmt = V(ctx).format === 'mov' ? 'mov' : 'edit';
  const progress = (step) => (p) => onStep({ step, text: p.text, progress: p, level: p.error ? 'error' : undefined });
  let file = null, outro = null;
  const onOutro = !deadlock && V(ctx).shot === 'Outro';
  // the intro is the move on screen with the animation chosen in Poses, for the length set in the form; with the Outro
  // move on screen only the outro is rendered
  if (form.intro && !onOutro) {
    file = await renderIntro(ctx, dir + '\\Videos\\Intro.mov', fmt, Number(form.introSeconds) || (deadlock ? 2.5 : 0), progress('render-intro'), signal);
    if (!file) return { ok: false, folder: dir, message: 'The intro was not rendered.' };
  }
  if (!deadlock && (form.outro || onOutro)) {
    outro = await renderOutro(ctx, dir + '\\Videos\\Outro.mov', fmt, Number(form.outroSeconds) || 5, progress('render-outro'), signal);
    if (!outro) return { ok: false, folder: dir, message: 'The outro was not rendered.' };
  }
  try {
    let data;
    if (deadlock) {
      data = {
        app: 'SkinShot Studio', version: 2, game: 'deadlock', created: new Date().toISOString(),
        hero: form.hero, skin: form.skin, name: fullName(form, true), credit: form.credit, accent: form.accent,
        video: file ? 'Videos/Intro.mov' : '', gameplay: form.gameplay || '',
      };
    } else {
      onStep({ step: 'icons', text: 'Writing the ability icons' });
      const have = [], set = chosenIcons(form, icons);
      for (const k of ['Q', 'W', 'E', 'R', 'P']) if (set[k]) { await writeAe(ctx, 'Icons/' + (k === 'P' ? 'Passive' : k) + '.png', set[k].png); have.push(k); }
      // paths are relative to the skin folder
      data = {
        app: 'SkinShot Studio', version: 2, created: new Date().toISOString(),
        champion: form.champion, skin: form.skin, name: fullName(form, false), accent: form.accent, text: form.text, credit: form.credit || '',
        video: file ? 'Videos/Intro.mov' : '', outro: outro ? 'Videos/Outro.mov' : '', iconFolder: 'Icons', icons: have,
      };
    }
    onStep({ step: 'json', text: 'Writing skinshot.json' });
    await writeAe(ctx, 'SkinShot/skinshot.json', new TextEncoder().encode(JSON.stringify(data, null, 2)));
    onStep({ step: 'send', text: 'Sending to After Effects' });
    const r = await ctx.invoke('ae_send');
    if (!r.ran) {
      onStep({ step: 'saved', text: r.exe ? 'Saved in Footages.' : 'Saved in Footages. After Effects was not found on this PC.', folder: r.folder });
      return { ok: true, ran: false, folder: r.folder };
    }
    onStep({ step: 'wait', text: r.started ? `Starting After Effects and opening the ${deadlock ? 'Deadlock' : 'Spotlight'} project…` : 'Loading it into After Effects…', folder: r.folder });
    const res = await waitForAfterEffects(ctx, r.started ? 300 : 120, signal);
    if (res.ok) onStep({ step: 'done', text: `After Effects is updated and saved as ${fullName(form, deadlock)}.aep.`, folder: r.folder });
    else if (res.stopped) onStep({ step: 'done', text: 'Saved in Footages. After Effects may still be loading it.', folder: r.folder });
    else if (res.timeout) onStep({ step: 'done', text: 'After Effects has not answered yet. It may still be starting; check it there.', folder: r.folder });
    else onStep({ step: 'error', level: 'error', text: 'After Effects could not finish: ' + String(res.message || '').split('\n')[0], folder: r.folder });
    return { ok: !!res.ok, ran: true, folder: r.folder, message: res.message };
  } catch (err) {
    return fail('Could not finish: ' + (err?.message || err), dir);
  }
}

/** Polls After Effects' small log every 1.5 s: { ok, message } when it is done, { timeout: true } after `seconds`, { stopped: true } on Cancel. */
export async function waitForAfterEffects(ctx, seconds, signal) {
  const until = Date.now() + seconds * 1000;
  while (Date.now() < until) {
    if (signal?.aborted) return { ok: false, stopped: true };
    await new Promise((res) => setTimeout(res, 1500));
    const r = await ctx.invoke('ae_result');
    if (r.done) return { ok: !!r.ok, message: r.message || '' };
  }
  return { ok: false, timeout: true };
}

/* ------------------------------------------------------------------ the page: panels, export bar, dialog */

/* ------------------------------------------------------------------ camera move tiles (video.js renderMovePreviews) */

const NO_FFMPEG = 'ffmpeg is not installed, so videos cannot be saved yet. Install it with: winget install ffmpeg';
const MOVE_W = 192, MOVE_H = 120, MOVE_FRAMES = 8;
/** name -> { canvas, g, frames: ImageData[], timer } */
const moves = new Map();
const movesState = { stale: true, busy: false, timer: 0 };

/** The move tiles need drawing again (the character, pose, look or the move's fine-tuning changed). */
function markMovesStale(ctx) {
  movesState.stale = true;
  clearTimeout(movesState.timer);
  movesState.timer = setTimeout(() => renderMovePreviews(ctx), 400);
}

/**
 * Renders every camera move with the character: a few frames from start to end through that move's camera,
 * without the map. Only while the Camera path tiles are on screen; frames are kept until something changes.
 */
async function renderMovePreviews(ctx) {
  if (!movesState.stale || !moves.size) return;
  const S = ctx.state;
  if (S.mode !== 'video' || S.tool !== 'shot' || !S.loaded || !ctx.engine?.videoOn()) return; // drawn when shown
  if (movesState.busy || st.exporting || st.playing || S.orbiting) { clearTimeout(movesState.timer); movesState.timer = setTimeout(() => renderMovePreviews(ctx), 400); return; }
  movesState.stale = false;
  movesState.busy = true;
  const all = shots(ctx);
  try {
    for (const [name, m] of moves) {
      const s = all[name];
      if (!s) continue;
      const frames = [];
      for (let i = 0; i < MOVE_FRAMES; i++) {
        // something changed or playback started: these frames are old already
        if (movesState.stale || st.exporting || st.playing || S.mode !== 'video' || !ctx.engine.videoOn()) { movesState.stale = true; return; }
        const t = (s.duration * i) / (MOVE_FRAMES - 1);
        const pic = await ctx.engine.videoRenderMove(name, t, st.time, MOVE_W, MOVE_H, 2).catch(() => null);
        if (pic) frames.push(new ImageData(new Uint8ClampedArray(pic.pixels.buffer, pic.pixels.byteOffset, pic.pixels.byteLength), pic.width, pic.height));
      }
      m.frames = frames;
      m.canvas.closest('.tile')?.classList.toggle('waiting', !frames.length);
      clearInterval(m.timer);
      if (frames.length) m.g.putImageData(frames[frames.length - 1], 0, 0);
    }
  } finally {
    movesState.busy = false;
    if (ctx.engine?.videoOn() && !st.exporting) ctx.engine.videoSetFrame(st.time);
    if (movesState.stale) markMovesStale(ctx);
  }
}

/** Mounts the studio into W3's panels (panels.js setMode) and plugs it into ctx. */
export function mountVideo(ctx, { motion, shotLeft, shotRight, exportBar }) {
  const ui = ctx.ui, v = V(ctx);
  const changed = () => ctx.changed();

  /* ----- Animation (right side of Poses in Video mode) ----- */
  let g = ui.group(motion, 'In the video');
  ui.showWhen(ui.note(motion, 'The Outro keeps the character standing in idle.'), () => isOutro(ctx));
  ui.showWhen(g, () => !isOutro(ctx));
  ui.toggle(g, 'Play the animation', v, 'animate', { onChange: changed, title: 'Off keeps the character frozen in the pose you picked for the whole video' });
  const timing = ui.group(motion, 'Timing');
  ui.slider(timing, 'Wait first', v, 'animDelay', { min: 0, max: 6, step: 0.05, unit: ' s', onChange: changed, title: 'The character idles for this long, then begins the animation' });
  ui.slider(timing, 'Speed', v, 'speed', { min: 0.1, max: 3, step: 0.05, unit: '×', onChange: changed, title: 'How fast the animation plays. 1 is as in the game' });
  ui.select(timing, 'Afterwards', v, 'animEnd', [['idle', 'Carry on in idle'], ['hold', 'Hold the last pose'], ['loop', 'Repeat']], { onChange: changed });
  ui.slider(timing, 'Start at', v, 'animStart', { min: 0, max: 1, step: 0.01, ...ui.pct, onChange: changed, title: 'Starts the animation part-way through' });
  ui.showWhen(timing, () => v.animate && !isOutro(ctx));
  const idleNote = ui.note(motion, '');
  ui.onRefresh(() => {
    const i = ctx.engine?.videoOn() ? ctx.engine.videoInfo().idle : -1;
    idleNote.textContent = i >= 0 ? `Then it carries on in ${ctx.state.clips[i] ? (ctx.prettyName ?? String)(ctx.state.clips[i].name).replace(/^Idle\b/, 'idle') : 'its idle'}.` : 'No clean idle, so the last pose is held.';
  });
  ui.showWhen(idleNote, () => v.animate && v.animEnd === 'idle' && !isOutro(ctx));

  /* ----- Camera path: the moves on the left ----- */
  const all = shots(ctx);
  ui.header(shotLeft, 'Camera path', { count: Object.keys(all).length });
  // each tile shows where the move ends; hovering plays the move as a little flipbook (video.js renderMovePreviews)
  for (const name of Object.keys(all)) {
    const canvas = ui.el('canvas', { width: MOVE_W, height: MOVE_H });
    moves.set(name, { canvas, g: canvas.getContext('2d'), frames: [], timer: 0 });
  }
  const shotGrid = ui.tiles(shotLeft, Object.keys(all).map((name) => ({ name, desc: `${all[name].hint || ''}${all[name].hint ? '. ' : ''}${MOVE_INFO[name] || ''}`, media: moves.get(name).canvas })), {
    // a pick plays the move once from the start, so what it does shows straight away (the Outro stands still: no play)
    onPick: (name) => {
      if (st.exporting) return;
      st.playing = false;
      chooseShot(ctx, name).then(() => { setFrame(ctx, 0); if (!all[name].outro) { st.playing = true; ctx.syncTimeline?.(); } });
    },
    isActive: (name) => v.shot === name,
    cls: 'vmove-tile',
  });
  shotGrid.classList.add('vmoves');
  // each tile: its length beside the name (as the animation tiles have), one line on what it does, and while the
  // pointer is on it a thin bar under the picture that runs with the flipbook
  const secs = (s) => (Math.round(s * 10) / 10).toFixed(1) + ' s';
  [...shotGrid.children].forEach((tile, i) => {
    const name = Object.keys(all)[i], m = moves.get(name);
    const len = ui.el('small'), run = ui.el('i', { class: 'vrun' });
    tile.querySelector('.n').append(len);
    tile.querySelector('.n').after(ui.el('span', { class: 'desc', text: MOVE_INFO[name] || '' }));
    tile.querySelector('.img').append(run);
    tile.setAttribute('aria-label', `${name}, ${MOVE_INFO[name] || ''}`);
    ui.onRefresh(() => {
      len.textContent = secs(v.shot === name ? v.length : all[name].duration);
      tile.classList.toggle('waiting', !m.frames.length);
    });
    tile.addEventListener('pointerenter', () => {
      if (m.frames.length < 2) return;
      let k = 0;
      clearInterval(m.timer);
      tile.classList.add('flip');
      const n = m.frames.length;
      m.timer = setInterval(() => { m.g.putImageData(m.frames[k], 0, 0); run.style.width = ((k + 1) / n) * 100 + '%'; k = (k + 1) % n; }, 110);
    });
    tile.addEventListener('pointerleave', () => {
      clearInterval(m.timer);
      tile.classList.remove('flip');
      run.style.width = '0';
      if (m.frames.length) m.g.putImageData(m.frames[m.frames.length - 1], 0, 0);
    });
  });

  /* ----- Camera path: its settings on the right ----- */
  // Reset puts the move's framing back as it was designed (turn, side, distance, height, pull back); the turned
  // character's map turn is undone with it, so the scene behind is as the scene had it
  const tuned = () => (v.face || 0) !== 0 || (v.side || 0) !== 0 || (v.zoom ?? 1) !== 1 || (v.lift || 0) !== 0 || (v.reveal || 0) !== 0;
  const resetBtn = ui.el('button', { type: 'button', text: 'Reset', title: 'Reset the framing\nPuts the turn, side, distance and height back as the move was designed', onclick: () => {
    const wrap = (a) => ((a + 540) % 360) - 180;
    if (v.face) { v.turn = wrap((v.turn || 0) + v.face); v.side = wrap((v.side || 0) + v.face); }
    Object.assign(v, { face: 0, side: 0, zoom: 1, lift: 0, reveal: 0 });
    ui.refreshAll(); changed();
  } });
  const head = ui.header(shotRight, v.shot || 'Camera path', { action: resetBtn });
  ui.onRefresh(() => { head.setTitle(v.shot || 'Camera path'); resetBtn.disabled = !tuned(); });
  g = ui.group(shotRight, 'Timing and focus');
  ui.slider(g, 'Length', v, 'length', { min: 2, max: 15, step: 0.05, unit: ' s', onChange: changed, title: 'How long the whole move takes' });
  ui.slider(g, 'Lens blur', v, 'blur', { min: 0, max: 2.5, step: 0.01, unit: '×', onChange: changed, title: 'Lens blur\nHow strongly this camera move\'s lens blurs what is behind the character; the character always stays sharp. Background blur under Map sets how far the map itself goes out of focus' });
  const fine = ui.group(shotRight, 'Fine-tune');
  // turning the character in place = the camera and the map both going the other way around them by the same angle
  const wrap = (a) => ((a + 540) % 360) - 180;
  let faceWas = v.face || 0;
  ui.onRefresh(() => { faceWas = v.face || 0; });
  ui.slider(fine, 'Turn character', v, 'face', {
    min: -180, max: 180, step: 1, unit: '°',
    onChange: () => { const d = v.face - faceWas; faceWas = v.face; v.side = wrap(v.side - d); v.turn = wrap(v.turn - d); v.scene = ''; changed(); },
    title: 'Spins the character where they stand. The camera and the scene stay as they are',
  });
  ui.slider(fine, 'Camera side', v, 'side', { min: -180, max: 180, step: 1, unit: '°', onChange: changed, title: 'Where the camera stands around the character. 0 is straight in front' });
  ui.slider(fine, 'Distance', v, 'zoom', { min: 0.6, max: 2, step: 0.01, unit: '×', onChange: changed, title: 'Closer or further away than the move was designed' });
  ui.slider(fine, 'Height', v, 'lift', { min: -0.4, max: 0.4, step: 0.01, ...ui.pct, onChange: changed, title: 'Moves the whole move up or down the character' });
  ui.showWhen(ui.slider(fine, 'Pull back at end', v, 'reveal', { min: 0, max: 1, step: 0.01, ...ui.pct, onChange: changed, title: 'Backs away further at the end to finish on the whole body' }), () => v.shot === 'Hero rise');
  ui.slider(fine, 'Dark corners', v, 'vignette', { min: 0, max: 1, step: 0.01, ...ui.pct, onChange: changed, title: 'Darkens the corners of the picture. Shows when a scene is on' });
  ui.toggle(fine, 'Motion blur', v, 'motionBlur', { onChange: changed, title: 'Fast camera moves smear a little, as on film. Shows in the exported video' });

  /* ----- export bar ----- */
  // the same shape as the picture's bar: two fields to a row, each one's name in its tip
  const sel = (host, key, tip, opts, after) => { const s = ui.select(host, null, v, key, opts, { onChange: () => { changed(); after?.(); } }); s.title = tip; return s; };
  const r1 = ui.el('div', { class: 'row' }), r2 = ui.el('div', { class: 'row' });
  exportBar.append(r1, r2);
  sel(r1, 'size', 'Video size', [['1920x1080', '1920 × 1080', 'HD'], ['2560x1440', '2560 × 1440', '2K'], ['3840x2160', '3840 × 2160', '4K'], ['1280x720', '1280 × 720'], '-', ['1080x1920', '1080 × 1920', 'Story'], ['1080x1080', '1080 × 1080', 'Square']], () => ctx.layout?.());
  sel(r1, 'fps', 'Frame rate', [[60, '60 fps', 'Smooth'], [30, '30 fps'], [24, '24 fps', 'Film']]);
  sel(r2, 'quality', 'Quality\nHow clean the light is. Higher takes longer', [[8, 'Draft quality', 'Fast'], [24, 'High quality'], [64, 'Best quality', 'Slow']]);
  sel(r2, 'format', 'Format\nMP4 keeps the scene, MOV has a transparent background', [['mp4', 'MP4', 'With scene'], ['mov', 'MOV', 'Transparent']]);
  // the same shape as Picture's bar: the main action alone on its row, the other one under it
  const exportRow = ui.buttons(exportBar, [{ label: 'Export video', primary: true, icon: 'clapperboard', onClick: () => exportVideo(), ref: (b) => { b.id = 'btn-export-video'; }, title: 'Renders the move as a video file (Ctrl E)' }]);
  const aeRow = ui.buttons(exportBar, [{ label: 'Send to After Effects', icon: 'send', onClick: () => openAeDialog(ctx), ref: (b) => { b.id = 'btn-ae'; }, title: "Renders the videos and loads them into your After Effects project" }]);
  // while a video renders the two actions make way for its progress and Cancel, in the same two rows
  const pFill = ui.el('span', { class: 'fill' }), pText = ui.el('span', { class: 'lbl' }), pVal = ui.el('span', { class: 'val' });
  const progress = ui.el('div', { class: 'ctl box vprogress', role: 'progressbar', 'aria-valuemin': '0', 'aria-valuemax': '100', hidden: true }, [pFill, pText, pVal]);
  let cancelBtn;
  const cancelRow = ui.buttons(exportBar, [{ label: 'Cancel', onClick: () => { st.abort?.abort(); cancelBtn.disabled = true; pText.textContent = 'Stopping'; pVal.textContent = ''; }, ref: (b) => { cancelBtn = b; b.id = 'btn-cancel-render'; } }]);
  cancelRow.hidden = true;
  cancelRow.before(progress);

  /** The panels, the view and the keys rest while a video renders: a changed setting would change it half way. */
  const lockable = ['left', 'right-body', 'timeline', 'frame'].map((id) => document.getElementById(id));
  const setRendering = (on) => {
    document.body.classList.toggle('rendering', on);
    for (const e of lockable) e.inert = on;
    for (const s of exportBar.querySelectorAll('select')) s.disabled = on;
    exportRow.hidden = aeRow.hidden = on;
    progress.hidden = cancelRow.hidden = !on;
    cancelBtn.disabled = false;
    ctx.syncTimeline?.();
  };
  window.addEventListener('keydown', (e) => {
    if (!document.body.classList.contains('rendering') || e.key === 'Tab' || (cancelBtn.contains(e.target) && /^(Enter| )$/.test(e.key))) return;
    e.preventDefault(); e.stopImmediatePropagation();
  }, true);
  // the camera follows the move in Video: dragging the view would only turn Picture's camera, unseen
  for (const type of ['pointerdown', 'wheel']) document.getElementById('frame').addEventListener(type, (e) => { if (ctx.state.mode === 'video') { e.preventDefault(); e.stopPropagation(); } }, { capture: true, passive: false });

  const left = (s) => (s < 90 ? `${Math.ceil(s)} s left` : `${Math.ceil(s / 60)} min left`);
  /** A render with its progress in the export bar. fn(signal, step): step({ text, frame, frames, secondsLeft, fraction }) */
  const runRender = async (fn) => {
    st.abort = new AbortController();
    let on = false;
    const step = (p) => {
      if (!p?.text || p.done || p.cancelled || p.error) return;
      if (!on) { on = true; setRendering(true); } // not while the save dialog is still asking
      if (p.resumed) { ctx.toast(`Carrying on from frame ${p.resumed + 1} of ${p.frames}.`); return; }
      if (st.abort.signal.aborted) return;
      const f = p.fraction ?? null, pct = f == null ? '' : Math.floor(f * 100) + '%';
      // the share done on the left, the time left (or the frame, until there is an estimate) on the right; the frame
      // number itself is in the timeline
      pText.textContent = p.frame ? `${p.part || 'Rendering'} ${pct}` : p.text;
      pVal.textContent = p.secondsLeft != null ? left(p.secondsLeft) : p.frame ? `${p.frame} / ${p.frames}` : '';
      progress.classList.toggle('busy', !p.frame); // starting or finishing: no share to show, a sheen instead
      pFill.style.width = (f ?? 0) * 100 + '%';
      if (f == null) progress.removeAttribute('aria-valuenow'); else progress.setAttribute('aria-valuenow', String(Math.floor(f * 100)));
      ctx.busy(p.frame ? `Rendering ${pct}` : p.text);
    };
    const signal = st.abort.signal;
    try {
      if (ctx.scene?.loading) { // a render without its map would be wrong: wait for it, Cancel still works
        step({ text: 'Waiting for the map' });
        await Promise.race([ctx.scene.showBackground(), new Promise((r) => signal.addEventListener('abort', r, { once: true }))]);
        if (signal.aborted) { return null; }
      }
      return await fn(signal, step);
    }
    finally { if (on) setRendering(false); ctx.busy(null); st.abort = null; }
  };
  ctx.runVideoRender = runRender;
  let asking = false; // the save dialog is open
  async function exportVideo() {
    if (!ctx.state.loaded || st.exporting || asking) return null;
    asking = true;
    let last = null, path = null, stopped = false;
    try {
      const check = await ctx.invoke('video_check').catch(() => ({ ffmpeg: false }));
      if (!check.ffmpeg) { ctx.toast(NO_FFMPEG, 'error'); return null; }
      const run = runRender((signal, step) => renderVideo(ctx, { pick: true, signal }, (p) => { step(p); last = p; }));
      const { signal } = st.abort;
      path = await run;
      stopped = signal.aborted;
    } finally { asking = false; }
    if (path) ctx.toast('Saved ' + path.split(/[\\/]/).pop(), '', { label: 'Show in folder', run: () => ctx.invoke('show_file', { path }) });
    else if (last?.cancelled || stopped) ctx.toast('Export cancelled.');
    else if (last?.error) ctx.toast(last.text, 'error');
    return path;
  }

  /* ----- the studio in ctx ----- */
  const length = () => Math.max(0.5, v.length);
  const enter = () => {
    if (!ctx.state.loaded || !ctx.engine) return;
    st.playing = false; st.time = 0;
    ctx.engine.videoEnter(deadlockOf(ctx));
    setFrame(ctx, 0);
    // the first time, the mode opened before this studio could tell it the video's size
    ctx.layout?.(); ctx.updateReadout?.();
    markMovesStale(ctx);
    ctx.generateStripSoon?.();
    ui.refreshAll();
    ctx.invoke('video_check').then((j) => { if (!j.ffmpeg) ctx.toast(NO_FFMPEG, 'error'); }).catch(() => {});
  };
  const leave = () => { st.playing = false; ctx.engine?.videoLeave(); };
  ctx.video = { enter, leave, exportVideo, sendToAfterEffects: () => openAeDialog(ctx), setFrame: (t) => setFrame(ctx, t), get time() { return st.time; } };
  ctx.videoSize = () => { const m = /^(\d+)x(\d+)$/.exec(v.size); return m ? [Number(m[1]), Number(m[2])] : [1920, 1080]; };
  ctx.videoPlaying = () => ctx.state.mode === 'video' && st.playing;
  ctx.videoMoving = () => ctx.state.mode === 'video' && st.playing;
  ctx.videoTimeline = {
    get time() { return st.shown ?? st.time; }, get length() { return length(); }, get busy() { return st.exporting; },
    get meta() { const n = Math.round(length() * v.fps); return `Frame ${Math.min(n, Math.round(this.time * v.fps))} of ${n}`; },
    get aspect() { const [w, h] = ctx.videoSize(); return w / h; },
    get name() { return v.shot; }, get rate() { return `${v.fps} fps`; }, get playing() { return st.playing; },
    /** A small picture of the move at `p` (0-1) of its length, without the map: the timeline's filmstrip. */
    frameAt(p, w, h) {
      const s = all[v.shot];
      if (!s || !ctx.engine?.videoOn()) return null;
      return Promise.resolve().then(() => ctx.engine.videoRenderMove(v.shot, p * s.duration, st.time, w, h, 2)).catch(() => null);
    },
    togglePlay() { if (st.exporting) return; if (!st.playing && st.time >= length() - 1e-3) st.time = 0; st.playing = !st.playing; },
    step(dir) { if (st.exporting) return; st.playing = false; setFrame(ctx, st.time + dir / v.fps); },
    scrub(p) { if (st.exporting) return; st.playing = false; setFrame(ctx, p * length()); },
  };
  // playback in real time; plays once and rests on the last frame, or starts over while Loop is on
  ctx.tickVideo = (ms) => {
    if (ctx.state.mode !== 'video' || st.exporting || !st.playing || !ctx.state.loaded) return;
    let t = st.time + Math.min(0.5, ms / 1000);
    if (t >= length()) {
      if (view.loop) t = 0;
      else { t = length(); st.playing = false; }
    }
    setFrame(ctx, t);
  };
  mountTransport(ctx);
  // settings, pose and model changes while the studio is on
  const live = () => ctx.state.mode === 'video' && !st.exporting && ctx.engine?.videoOn();
  ctx.on('settings', () => { markMovesStale(ctx); if (live()) { ctx.engine.videoUpdate(); setFrame(ctx, st.time); } });
  ctx.on('pose', () => { markMovesStale(ctx); if (live()) { ctx.engine.videoUpdate(ctx.state.clipIndex, ctx.state.time || 0); setFrame(ctx, st.time); } });
  ctx.on('model', () => { markMovesStale(ctx); if (ctx.state.mode === 'video' && !st.exporting) { ctx.engine.videoLeave(); enter(); } });
  ctx.on('tool', () => renderMovePreviews(ctx));
  ctx.renderMovePreviews = () => renderMovePreviews(ctx);
  ui.refreshAll();
}

/* ----- the player: Loop beside the transport, safe-area guides over the frame ----- */

// view options of the player only: kept on this PC, never in the settings (they would change the export's key)
const VIEW_KEY = 'huss.video.view';
const view = (() => { try { return { loop: false, safe: false, ...JSON.parse(localStorage.getItem(VIEW_KEY) || '{}') }; } catch { return { loop: false, safe: false }; } })();
const saveView = () => { try { localStorage.setItem(VIEW_KEY, JSON.stringify(view)); } catch { /* not kept */ } };

// Hugeicons Repeat and CenterFocus (free stroke-rounded), drawn like icons.js draws its own
const PLAYER_ICONS = {
  loop: '<path d="M16.3884 3L17.3913 3.97574C17.8393 4.41165 18.0633 4.62961 17.9844 4.81481C17.9056 5 17.5888 5 16.9552 5H9.19422C5.22096 5 2 8.13401 2 12C2 13.4872 2.47668 14.8662 3.2895 16"/><path d="M7.61156 21L6.60875 20.0243C6.16074 19.5883 5.93673 19.3704 6.01557 19.1852C6.09441 19 6.4112 19 7.04478 19H14.8058C18.779 19 22 15.866 22 12C22 10.5128 21.5233 9.13383 20.7105 8"/>',
  safe: '<path d="M9.13432 2.5C6.46805 2.56075 4.9107 2.81456 3.84664 3.87493C2.91537 4.80297 2.60406 6.10756 2.5 8.2M14.8657 2.5C17.532 2.56075 19.0893 2.81456 20.1534 3.87493C21.0846 4.80297 21.3959 6.10756 21.5 8.2M14.8657 21.5C17.532 21.4392 19.0893 21.1854 20.1534 20.1251C21.0846 19.197 21.3959 17.8924 21.5 15.8M9.13432 21.5C6.46805 21.4392 4.9107 21.1854 3.84664 20.1251C2.91537 19.197 2.60406 17.8924 2.5 15.8"/><path d="M16 12C16 14.2091 14.2091 16 12 16C9.79086 16 8 14.2091 8 12C8 9.79086 9.79086 8 12 8C14.2091 8 16 9.79086 16 12Z"/>',
};
function playerIcon(id, size = 16) {
  const t = document.createElement('template');
  t.innerHTML = `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${PLAYER_ICONS[id]}</svg>`;
  return t.content.firstChild;
}

/**
 * Loop goes into the timeline's transport group, the guides button at the end of its row (both only show in Video,
 * by video.css); the guides themselves lie over the frame: action safe (93%) and title safe (90%) with a centre mark.
 */
function mountTransport(ctx) {
  const ui = ctx.ui;
  const next = document.getElementById('btn-next'), row = next?.closest('.tl-row'), frame = document.getElementById('frame');
  if (!next || !row || !frame || document.getElementById('btn-loop')) return;
  const toggle = (id, key, label, tip) => {
    const b = ui.el('button', { type: 'button', id, class: 'icon vplayer', 'aria-label': label, 'aria-pressed': 'false', title: tip }, [playerIcon(key)]);
    const paint = () => { b.classList.toggle('on', !!view[key]); b.setAttribute('aria-pressed', String(!!view[key])); };
    b.addEventListener('click', () => { view[key] = !view[key]; saveView(); paint(); after(); });
    paint();
    return b;
  };
  const after = () => { guides.hidden = !view.safe; };
  const loop = toggle('btn-loop', 'loop', 'Loop', 'Loop\nPlays the move again from the start');
  const safe = toggle('btn-safe', 'safe', 'Safe areas', 'Safe areas\nAction safe and title safe, as TV and players crop the edges');
  next.after(loop);
  row.append(safe);
  const guides = ui.el('div', { class: 'vsafe', 'aria-hidden': 'true' }, [ui.el('i', { class: 'action' }), ui.el('i', { class: 'title' }), ui.el('i', { class: 'mid' })]);
  frame.append(guides);
  after();
}

/* ----- dialogs: one sheet over the window (title, body, footer) ----- */

let dialog = null;
/**
 * { sheet, body, foot, close }. Esc, the cross and a click outside close it; the window behind it rests meanwhile.
 * Tab stays inside the sheet. `enter`: Enter presses the footer's primary button (not from a text field, a list or
 * another button, which keep their own Enter); leave it off where the primary action writes somewhere that matters.
 */
export function openSheet(ctx, title, { text, cls = '', onClose, enter = false } = {}) {
  const ui = ctx.ui, main = document.getElementById('main'), was = document.activeElement;
  dialog?.close();
  const body = ui.el('div', { class: 'vbody' }), foot = ui.el('div', { class: 'vfoot' });
  const cross = ui.el('button', { type: 'button', class: 'icon', 'data-icon': 'x', 'aria-label': 'Close' });
  const sheet = ui.el('div', { class: 'vsheet ' + cls, role: 'dialog', 'aria-modal': 'true', 'aria-label': title, tabindex: '-1' }, [
    ui.el('div', { class: 'vhead' }, [ui.el('h2', { text: title }), cross]), text ? ui.el('p', { text }) : null, body, foot]);
  const veil = ui.el('div', { class: 'vveil' }, [sheet]);
  const onKey = (e) => {
    if (document.querySelector('.pop')) return; // an open list or colour picker takes its own keys
    e.stopPropagation(); // no app shortcuts behind a dialog
    if (e.key === 'Escape') { e.preventDefault(); close(); return; }
    if (e.key === 'Tab') {
      const all = [...sheet.querySelectorAll('button, input, select, textarea, [tabindex]:not([tabindex="-1"])')].filter((b) => !b.disabled && b.offsetParent);
      if (!all.length) return;
      const i = all.indexOf(document.activeElement);
      const to = e.shiftKey ? (i <= 0 ? all.length - 1 : -1) : (i < 0 || i === all.length - 1 ? 0 : -1);
      if (to >= 0) { e.preventDefault(); all[to].focus(); }
      return;
    }
    if (enter && e.key === 'Enter' && !e.repeat && !e.ctrlKey && !e.altKey) {
      const t = e.target;
      if (t.closest?.('button, input, select, textarea, [role=listbox]')) return;
      const go = foot.querySelector('button.primary:not([hidden])');
      if (go && !go.disabled) { e.preventDefault(); go.click(); }
    }
  };
  function close() {
    if (dialog?.veil !== veil) return;
    dialog = null;
    veil.remove();
    main.inert = false;
    document.removeEventListener('keydown', onKey);
    was?.focus?.({ preventScroll: true });
    onClose?.();
  }
  cross.addEventListener('click', close);
  veil.addEventListener('pointerdown', (e) => { if (e.target === veil) close(); });
  document.addEventListener('keydown', onKey);
  main.inert = true;
  dialog = { veil, close };
  return { sheet, body, foot, close, show: () => { document.body.append(veil); sheet.focus({ preventScroll: true }); } };
}

/** A hint bar; level 'stop' reads as an error. */
export const hint = (ui, text, level = 'info') => ui.el('div', { class: 'vnote ' + level }, [icon('info', 16), ui.el('span', { text })]);

/** Asks for the After Effects templates folder (Video needs it); `then` runs once it is known. */
export function openTemplatesDialog(ctx, then) {
  const ui = ctx.ui;
  const d = openSheet(ctx, 'After Effects templates', { cls: 'small', text: 'Video needs the folder that holds your After Effects templates. Choose it once and Huss remembers it.' });
  d.body.append(hint(ui, 'It holds “Spotlight Template” or “Deadlock Template”.'));
  const err = ui.el('div');
  d.body.append(err);
  const pick = ui.el('button', { type: 'button', class: 'primary', 'data-icon': 'folder-open', text: 'Choose folder…' });
  d.foot.append(ui.el('span', { class: 'grow' }), ui.el('button', { type: 'button', text: 'Not now', onclick: d.close }), pick);
  pick.addEventListener('click', async () => {
    pick.disabled = true;
    err.replaceChildren();
    try {
      const s = await ctx.invoke('templates_pick');
      if (!s) return;
      await ctx.readStatus?.();
      if (ctx.state.access.video) { d.close(); then?.(); }
    } catch (e) { err.replaceChildren(hint(ui, String(e?.message || e), 'stop')); } finally { pick.disabled = false; }
  });
  d.show();
}

/* ----- the Send to After Effects dialog (aftereffects.js build / buildDeadlock) ----- */

let aeOpening = false;
async function openAeDialog(ctx) {
  if (!ctx.state.loaded || st.exporting || aeOpening) return;
  aeOpening = true;
  const ui = ctx.ui, deadlock = deadlockOf(ctx);
  ctx.busy('Getting the skin ready');
  let start, champs = [], firstChecks = [];
  try {
    start = await aeForm(ctx);
    if (!deadlock) champs = await loadChampions(ctx);
    firstChecks = await aeChecks(ctx, start.form);
  } finally { ctx.busy(null); aeOpening = false; }
  const { form, suggestions, icons } = start;
  const onlyOutro = !deadlock && isOutro(ctx); // with the Outro on screen only the outro is rendered
  let timer = 0;
  const d = openSheet(ctx, 'Send to After Effects', { onClose: () => clearInterval(timer), text: deadlock
    ? "Renders the intro and loads it into the Deadlock project, saved as the skin's own project."
    : "Renders the videos and loads them into the Spotlight project, saved as the skin's own project." });
  // the dialog's controls refresh from their own list, let go with it
  const own = new Set();
  const refresh = () => own.forEach((f) => f());
  const where = ui.el('span', { class: 'vwhere' }), checks = ui.el('div', { class: 'vchecks' });
  const send = ui.el('button', { type: 'button', class: 'primary', 'data-icon': 'send', text: 'Render and send' });
  const pickTpl = ui.el('button', { type: 'button', 'data-icon': 'folder-open', text: 'Choose templates folder…', hidden: true });
  const folderLine = () => { where.textContent = 'Footages\\' + fullName(form, deadlock); where.title = 'Where the files go'; };
  let drawIcons = () => {};

  ui.collect(own, () => {
    const cols = [ui.el('div', { class: 'vcol' }), ui.el('div', { class: 'vcol' })];
    d.body.append(ui.el('div', { class: 'vcols' }, cols));
    const field = (host, label, key, placeholder) => {
      const input = ui.el('input', { type: 'text', spellcheck: 'false', placeholder });
      input.value = form[key] || '';
      input.addEventListener('input', () => { form[key] = input.value; folderLine(); checkSoon(); });
      ui.onRefresh(() => { if (document.activeElement !== input) input.value = form[key] || ''; });
      host.append(ui.el('label', { class: 'ctl box vfield' }, [ui.el('span', { class: 'lbl', text: label }), input]));
    };

    const names = ui.group(cols[0], 'Names');
    if (deadlock) field(names, 'Hero', 'hero', 'Hero name');
    else {
      const list = champs.map((c) => [c.id, c.name]);
      if (form.champId && !list.some(([id]) => id === form.champId)) list.unshift([form.champId, form.champion || form.champId]);
      ui.select(names, 'Champion', form, 'champId', list, { onChange: async () => {
        form.skin = withoutChampion(form.skin, nameOf(form.champId)); form.champion = nameOf(form.champId); folderLine(); refresh(); checkSoon();
        Object.assign(icons, await loadAbilityIcons(ctx, form.champId, championId(ctx))); drawIcons();
      } });
    }
    field(names, 'Skin', 'skin', 'Skin name');
    field(names, 'Made by', 'credit', 'Your name');

    const colours = ui.group(cols[0], deadlock ? 'Colour' : 'Colours');
    ui.color(colours, deadlock ? 'Theme colour' : 'Accent colour', form, 'accent', { onChange: () => refresh() });
    if (suggestions.length) {
      const dots = suggestions.map((c) => {
        const b = ui.el('button', { type: 'button', title: c.toUpperCase(), 'aria-label': c.toUpperCase(), style: `background:${c}`, onclick: () => { form.accent = c; refresh(); } });
        ui.onRefresh(() => b.classList.toggle('on', String(form.accent).toLowerCase() === c.toLowerCase()));
        return b;
      });
      colours.append(ui.el('div', { class: 'ctl box vswatches' }, [ui.el('span', { class: 'lbl', text: 'From the skin' }), ...dots]));
    }
    if (!deadlock) ui.color(colours, 'Text colour', form, 'text');

    const videos = ui.group(cols[1], 'Videos');
    if (onlyOutro) videos.append(hint(ui, 'Only the outro: it is the move on screen.'));
    else {
      ui.toggle(videos, 'Render the intro', form, 'intro', { onChange: refresh });
      ui.showWhen(ui.slider(videos, 'Intro length', form, 'introSeconds', deadlock ? { min: 1, max: 10, step: 0.5, unit: ' s' } : { min: 2, max: 20, step: 0.5, unit: ' s' }), () => form.intro);
    }
    if (!deadlock) {
      if (!onlyOutro) ui.toggle(videos, 'Render the outro', form, 'outro', { onChange: refresh });
      ui.showWhen(ui.slider(videos, 'Outro length', form, 'outroSeconds', { min: 2, max: 10, step: 0.5, unit: ' s' }), () => onlyOutro || form.outro);
    } else {
      const name = ui.el('span', { class: 'val' });
      const clear = ui.el('button', { type: 'button', class: 'icon', 'data-icon': 'x', title: 'Keep the recording that is in the project', 'aria-label': 'Remove the recording', onclick: () => { form.gameplay = ''; refresh(); } });
      ui.onRefresh(() => { name.textContent = form.gameplay ? form.gameplay.split(/[\\/]/).pop() : 'From the project'; clear.hidden = !form.gameplay; });
      videos.append(ui.el('div', { class: 'ctl box vfile' }, [ui.el('span', { class: 'lbl', text: 'Gameplay' }), name, clear,
        ui.el('button', { type: 'button', text: 'Choose…', onclick: async () => { const f = await ctx.invoke('pick_clip'); if (f) { form.gameplay = f; refresh(); } } })]));
    }

    if (!deadlock) {
      const box = ui.group(cols[1], 'Ability icons');
      const hasSkin = () => Object.keys(icons.skin).length > 0;
      const pick = (id, label) => ({ label, isOn: () => (form.icons === 'skin' && hasSkin() ? 'skin' : 'league') === id, onClick: () => { form.icons = id; refresh(); drawIcons(); } });
      let skinBtn;
      ui.buttons(box, [pick('league', "League's"), { ...pick('skin', "The skin's"), ref: (b) => { skinBtn = b; } }], { seg: true });
      const row = ui.el('div', { class: 'vicons' }), src = ui.el('div');
      box.append(row, src);
      drawIcons = () => {
        const set = chosenIcons(form, icons), fromSkin = set === icons.skin;
        skinBtn.disabled = !hasSkin();
        const slots = ['Q', 'W', 'E', 'R'], missing = slots.filter((k) => !set[k]);
        row.replaceChildren(...slots.map((k) => ui.el('div', { class: 'vicon' }, [set[k] ? ui.el('img', { src: set[k].url, alt: '', title: set[k].name || null }) : ui.el('span', { class: 'none' }), ui.el('b', { text: k })])));
        const text = missing.length === slots.length ? 'After Effects downloads the icons from the wiki by the champion name.'
          : missing.length ? `${missing.join(', ')} ${missing.length > 1 ? 'come' : 'comes'} from the wiki.`
            : hasSkin() ? '' : 'This skin has no icons of its own.';
        src.replaceChildren(...(text ? [hint(ui, text)] : []));
        src.hidden = !text;
      };
      drawIcons();
    }
  });

  d.body.append(checks);
  d.foot.append(where, pickTpl, ui.el('button', { type: 'button', text: 'Cancel', onclick: d.close }), send);
  // the checks again every 3 s while the dialog is open (files, disk, After Effects)
  let shown = null, soon = 0;
  const showChecks = (list) => {
    const key = JSON.stringify(list);
    if (key === shown) return;
    shown = key;
    checks.replaceChildren(...list.map((c) => hint(ui, c.text, c.level)));
    checks.hidden = !list.length;
    send.disabled = list.some((c) => c.level === 'stop');
    pickTpl.hidden = !list.some((c) => c.level === 'stop' && /Template|Footages folder|Ability Bar/.test(c.text));
  };
  const runChecks = async () => { const list = await aeChecks(ctx, form); if (dialog) showChecks(list); };
  const checkSoon = () => { clearTimeout(soon); soon = setTimeout(runChecks, 250); };
  pickTpl.addEventListener('click', async () => {
    try { if (await ctx.invoke('templates_pick')) { await ctx.readStatus?.(); runChecks(); } } catch (e) { ctx.toast(String(e?.message || e), 'error'); }
  });
  folderLine(); showChecks(firstChecks);
  d.show();
  refresh();
  timer = setInterval(runChecks, 3000);
  send.addEventListener('click', async () => {
    d.close();
    const res = await ctx.runVideoRender((signal, step) => sendToAfterEffects(ctx, form, { icons, signal, onStep: (s) => {
      if (s.progress) step({ ...s.progress, part: s.step === 'render-outro' ? 'Outro' : 'Intro' });
      else if (s.step === 'error') ctx.toast(s.text, 'error');
      else if (s.step === 'saved' || s.step === 'done') ctx.toast(s.text, '', { label: 'Show folder', run: () => ctx.invoke('ae_show') }, 9000);
      else if (s.step === 'wait') { ctx.toast(s.text); step({ text: 'Waiting for After Effects' }); }
      else step(s);
    } }));
    if (!res) ctx.toast('Nothing was sent.');
    else if (!res.ok && /not rendered/.test(res.message || '')) ctx.toast('Nothing was sent: ' + res.message);
  });
}
