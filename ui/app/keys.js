// Every keyboard shortcut in one place: the list below drives the key handler AND the "Keyboard shortcuts" dialog (?).
//
//   installKeys()         one window keydown handler (main.js calls it once)
//   openShortcuts()       the cheat sheet
//   CAMERA_KEYS           the number-pad camera views [{ id, label, hint: ['Ctrl', 'Num 1'], run() }] for the View panel's buttons
//   applyCamera(id)       what a camera key does (also ctx.applyCamera)
//   setFullscreen(on) / toggleFullscreen()   the viewport alone (ctx.setFullscreen), body.fs
//   cameraKeyHint(id)     "Ctrl Num 1" for a tooltip
//
// An entry: { id, group, label, keys: [{ code | key, ctrl, shift }], hint: [['Ctrl', 'Z']], modes, typing, run(e) }
//   keys     what triggers it (e.code, or e.key for "?"). ctrl means Ctrl or Cmd; shift must match unless shift: 'any'.
//   hint     what the dialog shows: one chip group per way to do it, shown with "or" between
//   modes    the app modes it works in (default Picture and Video)
//   typing   true: it also works while a text field has the focus
//   run(e)   returns false when it did not take the key (the search goes on)
// The timeline's own keys are decided in timeline.js (ctx.timelineKey); they are listed here so the sheet is complete.
import { ctx, $ } from './core.js';
import * as ui from './ui.js';
import { icon } from './icons.js';
import { TOOLS, showTool } from './panels.js';
import { pickSkin } from './skin.js';
import { closeMenu } from './menu.js';

const S = ctx.state;
const PV = ['picture', 'video'], ALL = ['picture', 'video', 'thumbnail'], PIC = ['picture'];

/* ------------------------------------------------------------ camera views (number pad, Blender's way) */

const DEG = Math.PI / 180;
/** The camera to a turn (0 = front, + toward the character's side) and a height, both in degrees, at the same distance. */
function aim(turn, height) {
  const e = ctx.engine;
  e.setAngle('Front'); // yaw 0 at the current distance; the rest is turning the eye round the target
  const c = e.camera(), t = c.target, d = Math.hypot(c.eye[0] - t[0], c.eye[1] - t[1], c.eye[2] - t[2]);
  const y = turn * DEG, p = height * DEG;
  e.setCamera(t[0] + d * Math.sin(y) * Math.cos(p) * AIM_SIGN, t[1] + d * Math.sin(p), t[2] + d * Math.cos(y) * Math.cos(p), t[0], t[1], t[2]);
}
const AIM_SIGN = 1;

function cameraMoved(angle, framing) {
  S.angle = angle;
  if (framing) S.framing = framing;
  ctx.overlayDirty = true;
  ctx.touchPreviews?.();
  ctx.generateStripSoon?.();
  ui.refreshAll();
  ctx.recordHistory?.(); // one undo step per camera key
}

export const CAMERA_KEYS = [
  { id: 'default', label: 'Default view', code: 'Numpad0', hint: ['Num 0'], tip: 'The game\'s own view',
    run: () => { ctx.engine.resetCamera(); cameraMoved(null, 'Thumbnail'); } },
  { id: 'front', label: 'Front', code: 'Numpad1', hint: ['Num 1'], run: () => { ctx.setAngle('Front'); } },
  { id: 'back', label: 'Back', code: 'Numpad1', ctrl: true, hint: ['Ctrl', 'Num 1'], run: () => { aim(180, 3); cameraMoved(null); } },
  { id: 'side', label: 'Side', code: 'Numpad3', hint: ['Num 3'], run: () => { ctx.setAngle('Side'); } },
  { id: 'side2', label: 'Other side', code: 'Numpad3', ctrl: true, hint: ['Ctrl', 'Num 3'], run: () => { aim(-85, 4); cameraMoved(null); } },
  { id: 'top', label: 'Top', code: 'Numpad7', hint: ['Num 7'], run: () => { aim(0, 82); cameraMoved(null); } },
  { id: 'face', label: 'Face', code: 'NumpadDecimal', hint: ['Num .'], run: () => { ctx.engine.frameShot('Close-up', true); cameraMoved(null, 'Close-up'); } },
];
export const cameraKeyHint = (id) => CAMERA_KEYS.find((k) => k.id === id)?.hint.join(' ') || '';
export function applyCamera(id) {
  const k = CAMERA_KEYS.find((x) => x.id === id);
  if (!k || !S.loaded || !ctx.engine) return;
  k.run();
}
ctx.applyCamera = applyCamera;
ctx.CAMERA_KEYS = CAMERA_KEYS;

export function resetView() { applyCamera('default'); }
ctx.resetView = resetView;

/* ------------------------------------------------------------ full screen (the viewport alone) */

let fs = false;
export function setFullscreen(on) {
  on = !!on && S.loaded && S.mode !== 'thumbnail';
  if (on === fs) return;
  fs = on;
  document.body.classList.toggle('fs', on);
  syncFullscreenButton();
  ctx.layout?.();
  if (on) ctx.toast('Esc or Shift F brings the panels back', '', null, 2600);
}
export const toggleFullscreen = () => setFullscreen(!fs);
ctx.setFullscreen = setFullscreen;
ctx.toggleFullscreen = toggleFullscreen;
ctx.isFullscreen = () => fs;
ctx.on('mode', () => { if (S.mode === 'thumbnail') setFullscreen(false); });

function syncFullscreenButton() {
  const b = $('btn-fullscreen');
  if (!b) return;
  b.dataset.icon = fs ? 'fullscreen-exit' : 'fullscreen';
  b.replaceChildren(icon(fs ? 'fullscreen-exit' : 'fullscreen', 18));
  b.classList.toggle('on', fs);
  b.setAttribute('aria-pressed', String(fs));
  b.setAttribute('aria-label', fs ? 'Leave full screen' : 'Full screen');
  b.dataset.tip = fs ? 'Leave full screen (Esc)' : 'Full screen (Shift F)';
  b.removeAttribute('title');
}

/* ------------------------------------------------------------ the list */

const k = (code, o = {}) => ({ code, ...o });
const tl = (e) => ctx.timelineKey(e);

export const KEYS = [
  { id: 'play', group: 'Playback', label: 'Play or pause', keys: [k('Space')], hint: [['Space']], run: tl },
  { id: 'step', group: 'Playback', label: 'Previous or next frame', keys: [k('Comma', { shift: 'any' }), k('Period', { shift: 'any' }), k('ArrowLeft', { shift: 'any' }), k('ArrowRight', { shift: 'any' })], hint: [[','], ['.']], run: tl },
  { id: 'step10', group: 'Playback', label: 'Ten frames at a time', keys: [], hint: [['Shift', ','], ['Shift', '.']] },
  { id: 'ends', group: 'Playback', label: 'Jump to start or end', keys: [k('Home'), k('End')], hint: [['Home'], ['End']], run: tl },
  { id: 'best', group: 'Playback', label: 'Best frame', keys: [k('KeyB')], hint: [['B']], run: tl },
  { id: 'in', group: 'Playback', label: 'Set the in point', keys: [k('KeyI')], hint: [['I']], run: tl },
  { id: 'out', group: 'Playback', label: 'Set the out point', keys: [k('KeyO')], hint: [['O']], run: tl },
  { id: 'clear', group: 'Playback', label: 'Clear in and out', keys: [k('KeyX')], hint: [['X']], run: tl },
  { id: 'speed', group: 'Playback', label: 'Change the speed', keys: [k('KeyS')], hint: [['S']], run: tl },
  { id: 'loop', group: 'Playback', label: 'Change the loop mode', keys: [k('KeyL', { shift: true })], hint: [['Shift', 'L']], run: tl },

  { id: 'undo', group: 'Edit', label: 'Undo', modes: ALL, keys: [k('KeyZ', { ctrl: true })], hint: [['Ctrl', 'Z']], run: () => ctx.undo(-1) },
  { id: 'redo', group: 'Edit', label: 'Redo', modes: ALL, keys: [k('KeyZ', { ctrl: true, shift: true }), k('KeyY', { ctrl: true })], hint: [['Ctrl', 'Shift', 'Z'], ['Ctrl', 'Y']], run: () => ctx.undo(1) },

  { id: 'reset', group: 'Camera', label: 'Reset the view', modes: PIC, keys: [k('KeyR')], hint: [['R']], run: () => resetView() },
  ...CAMERA_KEYS.map((c) => ({ id: 'cam-' + c.id, group: 'Camera', label: c.label + (c.id === 'default' ? '' : ' view'), modes: PIC, keys: [k(c.code, { ctrl: !!c.ctrl })], hint: [c.hint], run: () => applyCamera(c.id) })),
  { id: 'guides', group: 'Camera', label: 'Thirds guides', modes: PIC, keys: [k('KeyG')], hint: [['G']], run: () => ctx.toggleGuides() },
  { id: 'focus', group: 'Camera', label: 'Pick the sharp point', modes: PIC, keys: [k('KeyD')], hint: [['D']], run: () => ctx.setPickFocus(!S.pickFocus) },

  { id: 'fs', group: 'View', label: 'Full screen', keys: [k('KeyF', { shift: true })], hint: [['Shift', 'F']], run: () => toggleFullscreen() },
  { id: 'esc', group: 'View', label: 'Leave full screen, joints or focus', keys: [k('Escape')], hint: [['Esc']],
    run: () => { if (fs) setFullscreen(false); else if (S.pickFocus) ctx.setPickFocus(false); else if (S.poseMode) ctx.setPoseMode(false); else return false; } },
  { id: 'help', group: 'View', label: 'Keyboard shortcuts', modes: ALL, keys: [{ key: '?' }], hint: [['?']], run: () => openShortcuts() },

  { id: 'open', group: 'File', label: 'Open a skin', modes: ALL, typing: true, keys: [k('KeyO', { ctrl: true })], hint: [['Ctrl', 'O']], run: () => pickSkin('file') },
  { id: 'export', group: 'File', label: 'Export', modes: ALL, typing: true, keys: [k('KeyE', { ctrl: true })], hint: [['Ctrl', 'E']], run: () => (S.mode !== 'picture' ? ctx.exportPicture() : ctx.openExport()) },
  { id: 'export-now', group: 'File', label: 'Export with the last settings', modes: ALL, typing: true, keys: [k('KeyE', { ctrl: true, shift: true })], hint: [['Ctrl', 'Shift', 'E']], run: () => ctx.exportPicture() },
  { id: 'copy', group: 'File', label: 'Copy the picture', modes: ALL, keys: [k('KeyC', { ctrl: true, shift: true })], hint: [['Ctrl', 'Shift', 'C']], run: () => ctx.copyPicture?.() },
  { id: 'find', group: 'File', label: 'Search the poses', modes: ALL, typing: true, keys: [k('KeyF', { ctrl: true })], hint: [['Ctrl', 'F']], run: () => { showTool('pose'); $('pose-search')?.focus(); } },
];

/** The panel keys of the mode on screen (P Pose, C Camera ...): they follow TOOLS, so the sheet never drifts from the tabs. */
const toolKeys = () => (TOOLS[S.mode] || []).map((t) => ({ id: 'tool-' + t.value, group: 'Panels', label: t.label, keys: [k('Key' + t.key)], hint: [[t.key]], modes: [S.mode], run: () => showTool(t.value) }));

/* ------------------------------------------------------------ matching */

const same = (spec, e) => {
  if (spec.key ? e.key !== spec.key : e.code !== spec.code) return false;
  const ctrl = e.ctrlKey || e.metaKey;
  if (!!spec.ctrl !== ctrl || e.altKey) return false;
  if (spec.key) return true;
  return spec.shift === 'any' || !!spec.shift === e.shiftKey;
};

export function installKeys() {
  window.addEventListener('keydown', (e) => {
    const t = e.target;
    const typing = (t instanceof HTMLInputElement && t.type !== 'range' && t.type !== 'checkbox') || t instanceof HTMLSelectElement || t instanceof HTMLTextAreaElement || t?.isContentEditable;
    if (document.querySelector('.wn-veil:not([hidden])')) return; // a dialog is open: it has the keyboard
    const ctrl = e.ctrlKey || e.metaKey;
    if (S.mode === 'thumbnail' && ctrl && (e.code === 'KeyS' || e.code === 'KeyF')) { e.preventDefault(); return; }
    if (typing && !(ctrl && /^(KeyO|KeyE|KeyF)$/.test(e.code))) return;
    // a slider keeps the keys that move it; everything else (Space on a focused button too) is the app's shortcut
    if (t.type === 'range' && /^(Arrow|Home$|End$|Page)/.test(e.code)) return;
    for (const en of [...KEYS, ...toolKeys()]) {
      if (!(en.modes || PV).includes(S.mode) || !en.keys.some((s) => same(s, e))) continue;
      if (typing && !en.typing) continue;
      e.preventDefault();
      if (en.run(e) !== false) return;
    }
    // the timeline also listens to a few more (Shift + arrows, Home / End in Video)
    if (!ctrl && !e.altKey && S.mode !== 'thumbnail') ctx.timelineKey(e);
  });
}

/* ------------------------------------------------------------ the cheat sheet */

function chips(groups) {
  const wrap = ui.el('span', { class: 'ks-keys' });
  groups.forEach((g, i) => {
    if (i) wrap.append(ui.el('i', { text: 'or' }));
    const kb = ui.el('kbd');
    for (const c of g) kb.append(ui.el('span', { text: c }));
    wrap.append(kb);
  });
  return wrap;
}

let sheet = null;
export function openShortcuts() {
  if (sheet) return;
  closeMenu();
  const d = ui.sheet('Keyboard shortcuts', { size: 'wide', cls: 'ks', onClose: () => { sheet = null; } });
  sheet = d;
  const list = [...KEYS, ...toolKeys()].filter((en) => (en.modes || PV).includes(S.mode));
  // the order of the groups on the sheet, two columns
  const order = ['Playback', 'Edit', 'Panels', 'Camera', 'View', 'File'];
  const cols = [ui.el('div', { class: 'ks-col' }), ui.el('div', { class: 'ks-col' })];
  const left = ['Playback', 'Edit', 'Panels'];
  for (const g of order) {
    const rows = list.filter((en) => en.group === g);
    if (!rows.length) continue;
    const box = ui.el('section', { class: 'ks-group' }, [ui.el('h3', { text: g })]);
    for (const en of rows) box.append(ui.el('div', { class: 'ks-row' }, [ui.el('span', { class: 'ks-l', text: en.label }), chips(en.hint)]));
    cols[left.includes(g) ? 0 : 1].append(box);
  }
  d.body.append(ui.el('div', { class: 'ks-cols' }, cols));
  ui.footer(d, { ok: 'Done', cancel: null, onOk: () => d.close() });
  d.show();
}
ctx.openShortcuts = openShortcuts;

/* ------------------------------------------------------------ the floating bar's buttons */

$('btn-reset-view')?.addEventListener('click', () => resetView());
$('btn-fullscreen')?.addEventListener('click', () => toggleFullscreen());
$('btn-keys')?.addEventListener('click', () => openShortcuts());
ui.onRefresh(() => {
  for (const id of ['btn-reset-view', 'btn-fullscreen']) { const b = $(id); if (b) b.disabled = !S.loaded || S.mode === 'thumbnail'; }
  const r = $('btn-reset-view');
  if (r) r.hidden = S.mode !== 'picture';
});
syncFullscreenButton();
