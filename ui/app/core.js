// The shared app context: one object every module (and the wave-2 add-ons: scene, video, thumbnail, live) gets.
//
//   ctx.engine      the huss-engine Engine (web.rs + web_pose.rs API)
//   ctx.invoke      window.__TAURI__.core.invoke
//   ctx.settings    the 1.2.7-shaped settings object (call ctx.changed() after editing it)
//   ctx.state       what is open: game, root, models, clips, pose, mode, tool...
//   ctx.changed()   push settings to the engine, save them (debounced), refresh panels, record undo
//   ctx.busy(text)  the spinner on the view (null hides it); with no skin open it takes the place of the open prompt
//   ctx.toast(text, kind, action)
//   ctx.on(name, fn) / ctx.emit(name, data)   app events: 'model' (a model is on screen), 'pose' (pose changed),
//                   'mode' (Picture / Video / Thumbnail), 'settings'
import * as ui from './ui.js';
import { settings, saveSettings, merge } from './settings.js';

const tauri = window.__TAURI__;
export const invoke = (cmd, args, opts) => (tauri ? tauri.core.invoke(cmd, args, opts) : Promise.reject('Not running inside Huss (no Tauri bridge).'));
export const listen = (name, fn) => tauri?.event.listen(name, fn);

/*
 * Large replies (a model with its textures, a skin's clips) come through WebView2 shared memory: the command gets
 * `shared: true` and, when the reply is big, answers with a 24-byte note (HUSSHARE, token, length) while the bytes
 * arrive as a 'sharedbufferreceived' event (src-tauri bigreply.rs). invokeBig gives back the bytes either way.
 */
const sharedIn = new Map(); // token -> ArrayBuffer that arrived before its note
const sharedWait = new Map(); // token -> resolve, for a note that arrived first
window.chrome?.webview?.addEventListener('sharedbufferreceived', (e) => {
  if (e.additionalData?.huss !== 'reply') return;
  const id = e.additionalData.id, buf = e.getBuffer();
  const w = sharedWait.get(id);
  if (w) { sharedWait.delete(id); w(buf); } else sharedIn.set(id, buf);
});
const NOTE = [0x48, 0x55, 0x53, 0x53, 0x48, 0x41, 0x52, 0x45]; // HUSSHARE
export async function invokeBig(cmd, args = {}) {
  const r = await ctx.invoke(cmd, { ...args, shared: !!window.chrome?.webview });
  if (!(r instanceof ArrayBuffer) || r.byteLength !== 24) return r;
  const v = new DataView(r);
  if (!NOTE.every((b, i) => v.getUint8(i) === b)) return r;
  const id = Number(v.getBigUint64(8, true));
  if (sharedIn.has(id)) { const b = sharedIn.get(id); sharedIn.delete(id); return b; }
  return new Promise((resolve) => sharedWait.set(id, resolve));
}
/** Lets go of a reply's shared memory now instead of when it is collected (only once it is no longer needed). */
export function releaseBig(buf) {
  try { if (buf && window.chrome?.webview?.releaseBuffer && buf.byteLength >= 4 << 20) window.chrome.webview.releaseBuffer(buf); } catch {}
}
export const $ = (id) => document.getElementById(id);
export const nextFrame = () => new Promise((r) => requestAnimationFrame(r));

const handlers = new Map();
export const ctx = {
  tauri, invoke, listen, ui, settings, invokeBig, releaseBig,
  engine: null,
  state: {
    game: null, root: null, name: '', models: [], modelId: null, modelLabel: '', loaded: false,
    parts: [], clips: [], clipIndex: -1, playing: false,
    adjust: { headTurn: 0, headUp: 0, headTilt: 0, bodyTwist: 0, bodyLean: 0, bodySide: 0, lArmRaise: 0, lArmFwd: 0, lElbow: 0, rArmRaise: 0, rArmFwd: 0, rElbow: 0 },
    poseMode: false, selectedBone: -1, hoverBone: -1, pickFocus: false,
    framing: 'Thumbnail', angle: null, tool: 'pose', mode: 'picture',
    // the face and hand presets in force (the weights and joint turns themselves live in the engine)
    look: { expression: null, hands: { left: null, right: null } },
    poseFilter: 'all', poseFilterTouched: false, posesRanked: false,
    autoEV: 0, orbiting: false, exporting: false, access: { video: true },
  },
  on(name, fn) { if (!handlers.has(name)) handlers.set(name, new Set()); handlers.get(name).add(fn); },
  emit(name, data) { for (const f of handlers.get(name) || []) { try { f(data); } catch (e) { console.error(e); } } },
  busy(text) { $('busy').hidden = !text; if (text) $('busy-text').textContent = text; },
  toast: ui.toast,
  /** The settings changed: engine, save, panels, undo, previews. */
  changed() {
    pushSettings();
    saveSettings(settings);
    ui.refreshAll();
    ctx.overlayDirty = true;
    ctx.updateReadout?.();
    ctx.recordHistory?.();
    ctx.generateStripSoon?.();
    ctx.emit('settings');
  },
  overlayDirty: true,
  /** [w, h] of the picture being made: export size, thumbnail 1920x1080, or the video's size (W2 sets ctx.videoSize). */
  exportSize() {
    if (ctx.state.mode === 'video' && ctx.videoSize) return ctx.videoSize();
    if (ctx.state.mode === 'thumbnail') return [1920, 1080];
    const m = /^(\d+)x(\d+)$/.exec(settings.export?.size || '');
    return m ? [Number(m[1]), Number(m[2])] : [1920, 1080];
  },
};
window.__huss = ctx; // for the console and the automated checks (SKINSHOT_EVAL)
ctx.prettyName = (name) => prettyName(name); // for modules that only get ctx (video.js)

export function pushSettings() {
  if (!ctx.engine) return;
  ctx.engine.setSettings(JSON.stringify(settings));
}

/* ------------------------------------------------------------ undo / redo (100 steps, 350 ms) */
const history = { list: [], index: -1, timer: 0, restoring: false };
/** Everything an undo step brings back: settings, sliders, joint turns, expression, hand presets and the camera. */
const snapshot = () => {
  const e = ctx.engine, S = ctx.state;
  return JSON.stringify({
    s: settings, a: S.adjust,
    t: e && S.loaded ? e.tweaks() : '{}',
    m: e && S.loaded ? e.morphs() : '{}',
    l: S.look,
    c: e && S.loaded ? e.camera() : null,
    f: S.framing, g: S.angle,
  });
};
ctx.recordHistory = () => {
  if (history.restoring) return;
  clearTimeout(history.timer);
  history.timer = setTimeout(() => {
    const snap = snapshot();
    if (history.list[history.index] === snap) return;
    history.list.splice(history.index + 1);
    history.list.push(snap);
    if (history.list.length > 100) history.list.shift();
    history.index = history.list.length - 1;
    syncUndo();
  }, 350);
};
/** A new skin or model is up: its first state is the start of the undo list. */
ctx.resetHistory = () => {
  clearTimeout(history.timer);
  history.list = []; history.index = -1;
  history.list.push(snapshot()); history.index = 0;
  syncUndo();
};
ctx.restoreHistory = (dir) => {
  // a change still waiting for its 350 ms is a step of its own: take it now so undo does not skip it
  if (history.timer) {
    clearTimeout(history.timer); history.timer = 0;
    const now = snapshot();
    if (history.list[history.index] !== now) {
      history.list.splice(history.index + 1);
      history.list.push(now);
      history.index = history.list.length - 1;
    }
  }
  const i = history.index + (dir > 0 ? 1 : -1);
  if (i < 0 || i >= history.list.length) return;
  history.index = i;
  history.restoring = true;
  const snap = JSON.parse(history.list[i]), e = ctx.engine, S = ctx.state;
  merge(settings, snap.s);
  Object.assign(S.adjust, snap.a);
  if (e && S.loaded) {
    if (snap.t != null) e.setTweaks(snap.t);
    if (snap.m != null) e.setMorphs(snap.m);
    e.setAdjust(S.adjust);
    const c = snap.c;
    if (c) e.setCamera(c.eye[0], c.eye[1], c.eye[2], c.target[0], c.target[1], c.target[2]);
    if (snap.f) S.framing = snap.f;
    S.angle = snap.g ?? null;
    if (snap.l) S.look = JSON.parse(JSON.stringify(snap.l));
    e.invalidate();
    ctx.emit('pose');
    ctx.overlayDirty = true;
    ctx.generateStripSoon?.();
    ctx.touchPreviews?.();
  }
  ctx.changed();
  ctx.layout?.();
  history.restoring = false;
  syncUndo();
};
/** The two buttons act on what is on screen: in Thumbnail mode that is the thumbnail's own history. */
function syncUndo() {
  const t = ctx.state.mode === 'thumbnail' ? ctx.thumb : null;
  $('btn-undo').disabled = t ? t.canUndo?.(-1) === false : history.index <= 0;
  $('btn-redo').disabled = t ? t.canUndo?.(1) === false : history.index >= history.list.length - 1;
}
ctx.syncUndo = syncUndo;
ctx.on('mode', syncUndo);
ui.onRefresh(syncUndo);
ctx.undo = (dir = -1) => { if (ctx.state.mode === 'thumbnail') ctx.thumb?.undo?.(dir); else ctx.restoreHistory(dir); syncUndo(); };
$('btn-undo').addEventListener('click', () => ctx.undo(-1));
$('btn-redo').addEventListener('click', () => ctx.undo(1));

/* ------------------------------------------------------------ names */

/** "pool-party-briar-Main.modpkg" -> "Pool Party Briar", "Rimuru Tempest Talon V2.0.0 by DAKA" -> "Rimuru Tempest Talon" */
export function skinTitle(path) {
  let t = String(path || '').split(/[\\/]/).filter(Boolean).pop() || '';
  t = t.replace(/\.(modpkg|fantome|zip|wad\.client|client|wad|vpk)$/i, '');
  t = t.replace(/[-_]+/g, ' ').replace(/\s+by\s+.*$/i, '').replace(/\bv?\d+(\.\d+)+\b/gi, '').replace(/\b(main|final)\s*$/i, '').replace(/\s+/g, ' ').trim();
  return t.replace(/\b[a-z]/g, (c) => c.toUpperCase()) || 'Skin';
}

// words that animation names glue to "to": "idletohomeguard", "spell3toidle", "torun"
const ACTIONS = 'idle|run|homeguard|attack|walk|spell\\d?|channel|recall|dance|taunt|joke|laugh|death|cast|windup|exit|turn|haste';
/** "Ezreal_spell2_to_idle" -> "Spell2 to idle" (app.js prettyName). */
export function prettyName(name) {
  let s = String(name).split('/').pop().replace(/[_-]+/g, ' ').replace(/\s+/g, ' ').trim();
  const own = new Set([...(ctx.state.root ? skinTitle(ctx.state.root).split(' ') : []), ...String(ctx.state.modelLabel || '').split(/\s+/)].filter(Boolean).map((w) => w.toLowerCase()));
  const words = s.split(' ');
  let cut = 0;
  while (cut < words.length - 1 && own.has(words[cut].toLowerCase())) cut++;
  if (cut) while (cut < words.length - 1 && /^[a-z]{1,2}\d*$/i.test(words[cut])) cut++;
  s = words.slice(cut).join(' ');
  s = s.replace(new RegExp(`([a-z0-9])to(?=(${ACTIONS})\\b)`, 'gi'), '$1 to ').replace(new RegExp(`\\bto(?=(${ACTIONS})\\b)`, 'gi'), 'to ');
  s = s.replace(new RegExp(`\\b(${ACTIONS})to\\b`, 'gi'), '$1 to').toLowerCase().replace(/\bafk\b/g, 'AFK');
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/** RGBA pixels (top row first) into a 2D canvas context. */
export function putPixels(g, pic) {
  if (!pic) return;
  g.putImageData(new ImageData(new Uint8ClampedArray(pic.pixels.buffer, pic.pixels.byteOffset, pic.pixels.byteLength), pic.width, pic.height), 0, 0);
}
