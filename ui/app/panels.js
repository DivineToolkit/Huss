// The tool panels (app.js buildPanel): Picture mode has Pose / Camera / Lighting / Color / Effects, each with what
// you pick on the left and its settings on the right, bound to the settings exactly as 1.2.7's settings.js schema.
// Video mode's Map and Camera path tools and its Animation panel are mount points for W1 (scene.js) and W2
// (video.js); Thumbnail mode's Layers tool is W4's (thumb/index.js).
import { ctx, $, putPixels } from './core.js';
import { settings, TABLES, DEFAULTS, clone, merge, applyLook, isLook, applyPreset, isPreset, saveSettings } from './settings.js';
import * as ui from './ui.js';
import { icon } from './icons.js';
import { buildPoseList, pushAdjust, resetCustomPose, lookAtCamera } from './poses.js';

const S = ctx.state;
const L = {}, R = {};

export const TOOLS = {
  picture: [
    { value: 'pose', label: 'Pose', key: 'P' },
    { value: 'camera', label: 'Camera', key: 'C' },
    { value: 'light', label: 'Lighting', short: 'Light', key: 'L' },
    { value: 'look', label: 'Colour', key: 'K' },
    { value: 'finish', label: 'Effects', key: 'F' },
  ],
  video: [
    { value: 'pose', label: 'Animation', short: 'Motion', key: 'P' },
    { value: 'scene', label: 'Map', key: 'N' },
    { value: 'shot', label: 'Camera path', short: 'Camera', key: 'C' },
    { value: 'look', label: 'Colour', key: 'K' },
    { value: 'finish', label: 'Effects', key: 'F' },
  ],
  thumbnail: [{ value: 'thumb', label: 'Layers', key: 'L' }],
};

const ANGLE_INFO = { 'Front': 'Straight on', 'Left 3/4': 'Turned to the left', 'Right 3/4': 'Turned to the right', 'Hero (low)': 'Low, looking up', 'From above': 'High, looking down', 'Side': 'Profile', 'Back 3/4': 'Over the shoulder' };
const LIGHT_INFO = {
  'Soft front': 'Even light, gentle shadows', 'Classic': 'Soft light from the front left', 'Rembrandt': 'Light patch on the far cheek', 'Butterfly': 'High and centred',
  'Side': 'Half the face in shadow', 'From above': 'Straight down from overhead', 'From below': 'Spooky light from underneath', 'Backlit': 'Bright edges, darker front',
  'Rim only': 'Dark figure with a lit outline', 'Stage': 'Spotlight from above', 'High key': 'Bright, almost no shadow', 'Low key': 'Dark and moody', 'Flat': 'As it looks in the game',
};
const FINISH_INFO = {
  'None': 'The raw render', 'Cinematic': 'Soft glow, fine grain', 'Clean': 'A little glow and detail', 'Crisp': 'Sharp detail, light grain', 'Soft': 'Haze and glow',
  'Dreamy': 'Strong glow and haze', 'Film': 'Grain, fade and colour fringe', 'Matte': 'Lifted blacks', 'Glow': 'Bright parts bloom', 'Sticker': 'White outline', 'Thumbnail pop': 'Outline, glow and detail',
  'Epic': 'Bars, streaks, warm glow', 'Anamorphic': 'Blue lens streaks, bars', 'Halation': 'Red film glow on lights', 'Cinema bars': 'Wide 2.39 frame',
  'Light leak': 'Warm light from the edge', 'Dream haze': 'Soft glowing haze', 'Old film': 'Grain, fade, warm leak', 'VHS': 'Tape lines and colour bleed',
};

/* ------------------------------------------------------------ preset previews (looks, light, effects, angles) */

const previews = { look: new Map(), camera: new Map(), light: new Map(), finish: new Map() };
const stale = { look: true, camera: true, light: true, finish: true };
let previewTimer = 0, previewBusy = false;
function previewCanvas(tool, name, w = 176, h = 208) {
  const c = ui.el('canvas', { width: w, height: h });
  previews[tool].set(name, c.getContext('2d'));
  return c;
}
async function renderPreviews(tool) {
  if (!S.loaded || S.exporting || previewBusy) { stale[tool] = true; return; }
  stale[tool] = false;
  previewBusy = true;
  try {
    for (const [name, g] of previews[tool]) {
      const temp = clone(settings);
      if (tool === 'look') applyLook(temp, name);
      if (tool === 'light') applyPreset(temp.light, TABLES.lighting[name]);
      if (tool === 'finish') applyPreset(temp.fx, TABLES.effects[name]);
      temp.dof.enabled = false; temp.view.backdrop = 'dark'; temp.quality.samples = 8;
      const pic = await Promise.resolve().then(() => ctx.engine.renderPreview(JSON.stringify(temp), g.canvas.width, g.canvas.height, 4, tool === 'camera' ? name : undefined, undefined)).catch(() => null);
      if (pic) putPixels(g, pic);
      if (stale[tool] && !S.loaded) return;
    }
  } finally { previewBusy = false; }
}
function renderVisiblePreviews() {
  if (S.playing || S.orbiting || S.exporting || previewBusy) { clearTimeout(previewTimer); previewTimer = setTimeout(renderVisiblePreviews, 400); return; }
  if (stale[S.tool]) renderPreviews(S.tool);
}
/** The shot changed: refresh the previews once things settle (only the ones on screen are drawn). */
ctx.touchPreviews = () => {
  for (const k of Object.keys(stale)) stale[k] = true;
  clearTimeout(previewTimer);
  previewTimer = setTimeout(renderVisiblePreviews, 350);
};

/* ------------------------------------------------------------ tools and modes */

export function showTool(id) {
  const mode = S.mode;
  if (!TOOLS[mode].some((t) => t.value === id)) id = TOOLS[mode][0].value;
  S.tool = id;
  if (!$('tools').children.length) buildToolTabs();
  const left = L[id], right = mode === 'video' && id === 'pose' ? R.motion : mode === 'thumbnail' ? R.thumb : R[id];
  for (const p of Object.values(L)) p.hidden = p !== left;
  for (const p of Object.values(R)) p.hidden = p !== right;
  $('left-body').scrollTop = 0; $('right-body').scrollTop = 0;
  if (id !== 'pose' && S.poseMode) ctx.setPoseMode(false);
  renderVisiblePreviews();
  ui.refreshAll();
  ctx.emit('tool', id);
}
ctx.showTool = showTool;

function buildToolTabs() {
  // one row of buttons across the panel: the chosen tool shows its name, the others only their icon
  const host = $('tools');
  host.replaceChildren();
  for (const t of TOOLS[S.mode]) {
    const b = ui.el('button', { type: 'button', 'data-v': t.value, title: `${t.label} (${t.key})`, 'aria-label': t.label }, [icon(t.value, 16), ui.el('span', { class: 'lbl', text: t.label })]);
    b.tool = t;
    b.addEventListener('click', () => showTool(t.value));
    host.append(b);
  }
  host.hidden = TOOLS[S.mode].length < 2;
  host.dataset.still = '1'; // freshly built: place without animating
  if (!host.dataset.bound) {
    host.dataset.bound = '1';
    ui.onRefresh(() => layoutToolTabs(host));
    new ResizeObserver(() => { host.dataset.still = '1'; layoutToolTabs(host); }).observe(host);
  }
  ui.refreshAll();
}

/** Exact pixel widths, so the change animates smoothly: the chosen button is as wide as its icon and name,
 *  the others share the rest with their icon centred, never narrower than a 32px square. When the name does not
 *  fit beside them (a narrow window), the chosen one says its short name ("Camera path" becomes "Camera"). */
function layoutToolTabs(host) {
  const btns = [...host.querySelectorAll('button')];
  const cs = getComputedStyle(host);
  const W = host.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
  if (!btns.length || W <= 0) return;
  const GAP = 6, ICON = 16, PAD_ON = 12, MIN = 32;
  const on = btns.find((b) => b.dataset.v === S.tool);
  const n = btns.length - (on ? 1 : 0);
  const room = Math.floor(W) - GAP * (btns.length - 1) - MIN * n; // the most the chosen one may take
  // the text's own width with its fraction (scrollWidth rounds it down, and a cut pixel shows as an ellipsis)
  const range = document.createRange();
  const textW = (lbl) => { range.selectNodeContents(lbl); return range.getBoundingClientRect().width; };
  const widthOf = (lbl) => Math.ceil(PAD_ON + ICON + 6 + textW(lbl) + PAD_ON + 2); // + its 1px borders
  for (const b of btns) { const l = b.querySelector('.lbl'); if (l.textContent !== b.tool.label) l.textContent = b.tool.label; }
  let onW = 0;
  if (on) {
    const lbl = on.querySelector('.lbl');
    onW = widthOf(lbl);
    if (onW > room && on.tool.short) { lbl.textContent = on.tool.short; onW = widthOf(lbl); }
    onW = Math.min(onW, Math.max(room, MIN));
  }
  // whole pixels only (soft edges otherwise): the leftover pixels go one each to the first chips
  const free = Math.floor(W) - GAP * (btns.length - 1) - onW;
  const base = Math.floor(free / n);
  let extra = free - base * n;
  const still = host.dataset.still === '1';
  if (still) host.classList.add('still');
  for (const b of btns) {
    const isOn = b === on;
    const w = isOn ? onW : base + (extra-- > 0 ? 1 : 0);
    b.classList.toggle('on', isOn);
    b.style.width = w + 'px';
    b.style.paddingLeft = (isOn ? PAD_ON : Math.floor((w - ICON) / 2)) + 'px';
  }
  if (still) { host.offsetWidth; host.classList.remove('still'); delete host.dataset.still; }
}

/** Loads a wave-2 add-on module; null when it is not installed yet. */
const addons = {};
// path is from ui/ ('./thumb/index.js' = ui/thumb/index.js), not from this file in ui/app/
async function addon(path) {
  if (!(path in addons)) addons[path] = await import(new URL('../' + path.replace(/^\.\//, ''), import.meta.url).href).catch((e) => { console.info(`add-on ${path} not loaded:`, e.message || e); return null; });
  return addons[path];
}
const missing = (host, text) => { if (!host.querySelector('.mount-missing')) host.append(ui.el('div', { class: 'mount-missing', text })); };

export async function setMode(mode) {
  if (S.exporting) { ctx.toast('Wait for the export to finish, or cancel it first.'); return; }
  if (mode === 'video' && !S.access.video) { askTemplates(); return; }
  if (mode === 'thumbnail' && !S.loaded) { ctx.toast('Open a skin first: the thumbnail uses its character.'); return; }
  const was = S.mode;
  if (was === mode) return;
  if (was === 'video') ctx.video?.leave?.();
  if (was === 'thumbnail') ctx.thumb?.leave?.();
  if (S.poseMode) ctx.setPoseMode(false);
  ctx.setPickFocus(false);
  S.playing = false;
  S.mode = mode;
  document.body.dataset.mode = mode;
  // the per-skin exposure correction is for Picture mode; video scenes keep the exposure matched to the game
  ctx.engine?.setAutoExposure(mode === 'video' ? 0 : S.autoEV);
  $('thumb-host').hidden = mode !== 'thumbnail';
  $('frame').hidden = mode === 'thumbnail';
  buildToolTabs();
  showTool(mode === 'thumbnail' ? 'thumb' : S.tool);
  ctx.layout();
  ctx.updateReadout();
  ctx.syncTimeline(true);
  ctx.emit('mode', mode);

  if (mode === 'video') {
    // W2: ui/video.js exports mountVideo(ctx, { motion, sceneLeft, sceneRight, shotLeft, shotRight, exportBar }) and
    // keeps ctx.video = { enter, leave }, ctx.videoTimeline, ctx.videoSize, ctx.tickVideo for the studio.
    const m = await addon('./video.js');
    if (m?.mountVideo && !ctx.video) m.mountVideo(ctx, { motion: R.motion, shotLeft: L.shot, shotRight: R.shot, exportBar: $('export-bar-video') });
    if (!m?.mountVideo) {
      missing(R.motion, 'Video studio: ui/video.js (wave 2, W2) is not installed yet.');
      fallbackVideoBar(m);
    }
    // W1: ui/scene.js exports mountScenePanel(left, right, ctx): the map picker and setScene / setBackground
    const sc = await addon('./scene.js');
    if (sc?.mountScenePanel && !L.scene.dataset.mounted) { L.scene.dataset.mounted = '1'; sc.mountScenePanel(L.scene, R.scene, ctx); }
    else if (!sc?.mountScenePanel) missing(L.scene, 'Map picker: ui/scene.js (wave 2, W1) is not installed yet.');
    ctx.video?.enter?.();
  }
  if (mode === 'thumbnail') {
    // the map picker for the thumbnail's background needs the maps, which live in Video's Map panel
    const sc = await addon('./scene.js');
    if (sc?.mountScenePanel && !L.scene.dataset.mounted) { L.scene.dataset.mounted = '1'; sc.mountScenePanel(L.scene, R.scene, ctx); }
    // W4: ui/thumb/index.js exports openThumbnailEditor(host, ctx, { left, right }) → { leave(), exportPng() }
    const m = await addon('./thumb/index.js');
    if (m?.openThumbnailEditor) ctx.thumb = await m.openThumbnailEditor($('thumb-host'), ctx, { left: L.thumb, right: R.thumb, bar: $('export-bar-thumb') });
    else { missing($('thumb-host'), 'Thumbnail editor: ui/thumb/index.js (wave 2, W4) is not installed yet.'); missing(L.thumb, 'Layers come with the thumbnail editor.'); }
  }
  ui.refreshAll();
}
ctx.setMode = setMode;
/** The map picker's code, mounted off screen if no mode has done it yet (Picture backdrops use it: app/backdrop.js). */
ctx.ensureScene = async () => {
  if (ctx.scene) return ctx.scene;
  const sc = await addon('./scene.js');
  if (sc?.mountScenePanel && !L.scene.dataset.mounted) { L.scene.dataset.mounted = '1'; sc.mountScenePanel(L.scene, R.scene, ctx); }
  return ctx.scene || null;
};

/** Without W2's studio: the two buttons still call its exported functions if they exist. */
function fallbackVideoBar(m) {
  const bar = $('export-bar-video');
  if (bar.dataset.built) return;
  bar.dataset.built = '1';
  const run = async (fn, label) => {
    if (!m?.[fn]) { ctx.toast(`${label} needs ui/video.js (W2).`); return; }
    S.exporting = true;
    try { await m[fn](ctx.engine, { ctx, settings: settings.video }, (p) => ctx.busy(`${label} ${Math.round(p * 100)}%`)); }
    catch (e) { ctx.toast(`${label} failed: ${e.message || e}`, 'error'); }
    finally { S.exporting = false; ctx.busy(null); }
  };
  ui.buttons(bar, [
    { label: 'Export video', primary: true, icon: 'clapperboard', onClick: () => run('renderVideo', 'Export video'), ref: (b) => { b.id = 'btn-export-video'; } },
    { label: 'Send to After Effects', icon: 'send', onClick: () => run('sendToAfterEffects', 'Send to After Effects'), ref: (b) => { b.id = 'btn-ae'; } },
  ]);
}

function lockedText() {
  return 'Video needs your After Effects templates folder. Click to choose it.';
}

/** Video is locked until the After Effects templates folder is known: ask for it, then open Video. */
let asking = false;
async function askTemplates() {
  if (asking) return;
  asking = true;
  try {
    const { openTemplatesDialog } = await import('../video.js');
    openTemplatesDialog(ctx, () => setMode('video'));
  } finally { asking = false; }
}
ctx.askTemplates = askTemplates;

export function buildModeSwitch() {
  const items = [{ value: 'picture', label: 'Picture' }, { value: 'video', label: 'Video' }, { value: 'thumbnail', label: 'Thumbnail' }];
  ui.seg($('mode'), items, { get: () => S.mode, set: (v) => setMode(v) });
  ui.onRefresh(() => {
    const b = document.querySelector('#mode button[data-v=video]');
    if (b) { b.hidden = false; b.classList.toggle('locked', !S.access.video); b.title = S.access.video ? '' : lockedText(); }
  });
}

/* ------------------------------------------------------------ panels */

/** A picker's tiles are previews of the open skin: with none open, a note in their place (as the Pose list has)
 *  and no count beside the heading. */
function untilSkin(head, grid, what) {
  const count = head.el.querySelector('small');
  const note = ui.el('div', { class: 'note', text: `Open a skin to see its ${what}.` });
  grid.after(note);
  ui.onRefresh(() => { grid.hidden = !S.loaded; note.hidden = S.loaded; if (count) count.hidden = !S.loaded; });
}

function pane(host, id, store) {
  const p = ui.el('div', { class: 'pane', 'data-tool': id, hidden: true });
  host.append(p);
  store[id] = p;
  return p;
}

export function buildPanel() {
  const s = settings;
  const on = { onChange: () => ctx.changed() };
  const left = $('left-body'), right = $('right-body');
  for (const id of ['pose', 'camera', 'light', 'look', 'finish', 'scene', 'shot', 'thumb']) pane(left, id, L);
  for (const id of ['pose', 'motion', 'camera', 'light', 'look', 'finish', 'scene', 'shot', 'thumb']) pane(right, id, R);
  Object.assign(ctx, { panes: { left: L, right: R } });

  /* ===== Pose ===== */
  buildPoseList(L.pose);
  ui.header(R.pose, 'Adjust pose', { action: ui.el('button', { type: 'button', text: 'Reset', title: 'Reset the pose', onclick: resetCustomPose }) });
  const adj = { onChange: pushAdjust };
  let g = ui.group(R.pose, 'Head');
  ui.slider(g, 'Turn', S.adjust, 'headTurn', { min: -70, max: 70, step: 1, unit: '°', ...adj });
  ui.slider(g, 'Nod', S.adjust, 'headUp', { min: -40, max: 40, step: 1, unit: '°', ...adj, title: 'Up and down' });
  ui.slider(g, 'Tilt', S.adjust, 'headTilt', { min: -30, max: 30, step: 1, unit: '°', ...adj });
  ui.buttons(g, [
    { label: 'Face camera', onClick: lookAtCamera, title: 'Turns the head toward the camera' },
    { label: 'Reset head', onClick: () => { Object.assign(S.adjust, { headTurn: 0, headUp: 0, headTilt: 0 }); pushAdjust(); ui.refreshAll(); }, title: 'Puts the head back as the pose had it' },
  ]);
  g = ui.group(R.pose, 'Body');
  ui.slider(g, 'Twist', S.adjust, 'bodyTwist', { min: -45, max: 45, step: 1, unit: '°', ...adj });
  ui.slider(g, 'Lean', S.adjust, 'bodyLean', { min: -30, max: 30, step: 1, unit: '°', ...adj, title: 'Forward and back' });
  ui.slider(g, 'Side bend', S.adjust, 'bodySide', { min: -30, max: 30, step: 1, unit: '°', ...adj });
  const armSide = { v: 'l' };
  g = ui.group(R.pose, 'Arms');
  ui.buttons(g, [
    { label: 'Left arm', onClick: () => { armSide.v = 'l'; ui.refreshAll(); }, isOn: () => armSide.v === 'l' },
    { label: 'Right arm', onClick: () => { armSide.v = 'r'; ui.refreshAll(); }, isOn: () => armSide.v === 'r' },
  ], { seg: true });
  for (const key of ['l', 'r']) {
    const box = ui.el('div');
    ui.slider(box, 'Raise', S.adjust, key + 'ArmRaise', { min: -90, max: 90, step: 1, unit: '°', ...adj });
    ui.slider(box, 'Forward', S.adjust, key + 'ArmFwd', { min: -90, max: 90, step: 1, unit: '°', ...adj });
    ui.slider(box, 'Elbow', S.adjust, key + 'Elbow', { min: -40, max: 140, step: 1, unit: '°', ...adj });
    g.append(ui.showWhen(box, () => armSide.v === key));
  }
  ui.showWhen(g, () => !S.loaded || ctx.engine?.hasArms());
  g = ui.group(R.pose, 'Joints');
  ui.buttons(g, [
    { label: 'Edit on picture', onClick: () => ctx.setPoseMode(!S.poseMode), ref: (b) => { b.id = 'btn-pose'; }, isOn: () => S.poseMode, title: 'Shows the joints as dots on the character' },
    { label: 'Reset joint', onClick: () => { const i = S.selectedBone; if (S.loaded && i >= 0) { ctx.engine.clearTweak(i); ctx.engine.beginTweak(i); ctx.emit('pose'); } }, title: 'Undoes the changes to the selected joint', ref: (b) => { ui.onRefresh(() => { b.disabled = !S.poseMode || S.selectedBone < 0; }); } },
  ]);
  g.append(ui.el('div', { id: 'bone-name', class: 'note', hidden: true })); // the picked joint (viewport.js selectBone)
  const model = ui.more(R.pose, 'Model');
  model.open = true;
  ui.slider(model, 'Smooth bends', s.model, 'smooth', { min: 0, max: 1, step: 0.01, ...ui.pct, onChange: () => { ctx.changed(); ctx.engine?.repose(); }, title: 'Repairs creases at hips, chest and armpits when joints bend' });
  ui.toggle(model, 'Double sided', s.model, 'doubleSided', on);
  const sway = { on: false };
  const swayRow = ui.toggle(model, 'Cloth sway', sway, 'on', { onChange: (v) => { ctx.engine?.setClothSway(v); }, title: 'Coat and hair move gently in videos' });
  ui.onRefresh(() => { sway.on = S.loaded && !!ctx.engine?.clothSway(); });
  ui.showWhen(swayRow, () => S.game === 'deadlock');
  model.append(ui.el('div', { id: 'parts-list', class: 'parts' }));

  /* ===== Camera ===== */
  // framing (how much of the character the picture shows) lives with the camera, under the same kind of heading
  ui.header(L.camera, 'Framing');
  L.camera.append($('frame-seg'));
  const angleHead = ui.header(L.camera, 'Angle', { count: Object.keys(TABLES.angles).length });
  untilSkin(angleHead, ui.tiles(L.camera, Object.keys(TABLES.angles).map((name) => ({ name, desc: ANGLE_INFO[name], media: previewCanvas('camera', name) })), { onPick: (n) => ctx.setAngle(n), isActive: (n) => S.angle === n }), 'angles');
  const camHead = ui.header(R.camera, 'Camera');
  ui.onRefresh(() => camHead.setTitle(S.angle || 'Custom angle'));
  g = ui.group(R.camera, 'Lens');
  ui.slider(g, 'Zoom', s.camera, 'focal', { min: 14, max: 300, step: 1, log: true, unit: ' mm', ...on, title: 'Long lenses flatten the face and look cinematic' });
  ui.slider(g, 'Tilt', s.camera, 'roll', { min: -45, max: 45, step: 0.5, unit: '°', ...on });
  g = ui.group(R.camera, 'Background blur');
  ui.toggle(g, 'Blur the background', s.dof, 'enabled', on);
  // the blur's own settings only while it is on
  const blurOn = () => !!s.dof.enabled;
  ui.showWhen(ui.slider(g, 'Amount', s.dof, 'blur', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on }), blurOn);
  ui.showWhen(ui.select(g, 'Sharp on', s.dof, 'focus', [['face', 'The face'], ['target', 'Centre of the shot'], ['point', 'A point I pick']], on), blurOn);
  ui.showWhen(ui.slider(g, 'Distance', s.dof, 'distance', { min: 0, max: 50, step: 0.01, unit: ' m', ...on, title: '1.7 m is the character\'s height' }), () => blurOn() && s.dof.focus === 'point');
  ui.showWhen(ui.buttons(g, [{ label: 'Pick the sharp point', onClick: () => ctx.setPickFocus(!S.pickFocus), isOn: () => S.pickFocus, title: 'Or double-click the character (D)' }]), blurOn);

  /* ===== Lighting ===== */
  untilSkin(ui.header(L.light, 'Lighting', { count: Object.keys(TABLES.lighting).length }), ui.tiles(L.light, Object.keys(TABLES.lighting).map((name) => ({ name, desc: LIGHT_INFO[name], media: previewCanvas('light', name) })), {
    onPick: (name) => { applyPreset(s.light, TABLES.lighting[name]); ctx.changed(); },
    isActive: (name) => isPreset(s.light, TABLES.lighting[name]),
  }), 'lighting');
  const lightHead = ui.header(R.light, 'Lighting', { action: ui.el('button', { type: 'button', text: 'Reset', title: 'Reset the light', onclick: () => { merge(s.light, clone(DEFAULTS.light)); merge(s.highlights, clone(DEFAULTS.highlights)); ctx.changed(); } }) });
  ui.onRefresh(() => lightHead.setTitle(Object.keys(TABLES.lighting).find((n) => isPreset(s.light, TABLES.lighting[n])) || 'Custom light'));
  ui.showWhen(ui.note(R.light, 'The map lights the character. Change it in Map.'), () => S.mode === 'video' && s.video.sceneLight && s.video.background !== 'none');
  g = ui.group(R.light, 'Main light');
  ui.slider(g, '3D lighting', s.light, 'relight', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: '0 keeps the flat painted texture from the game, 100 lights the model fully' });
  ui.slider(g, 'Strength', s.light, 'key', { min: 0, max: 4, step: 0.01, ...ui.pct, ...on });
  ui.slider(g, 'Side', s.light, 'keyAz', { min: -180, max: 180, step: 1, unit: '°', ...on });
  ui.slider(g, 'Height', s.light, 'keyEl', { min: -30, max: 89, step: 1, unit: '°', ...on });
  ui.color(g, 'Colour', s.light, 'keyColor', on);
  g = ui.group(R.light, 'Fill and shadow');
  ui.slider(g, 'Fill light', s.light, 'fill', { min: 0, max: 2, step: 0.01, ...ui.pct, ...on, title: 'Softens the shadow side' });
  ui.slider(g, 'Soft shading', s.light, 'soft', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Darkens creases naturally: under the chin, between arm and body' });
  ui.toggle(g, 'Cast shadows', s.light, 'shadows', on);
  ui.showWhen(ui.slider(g, 'Shadow softness', s.light, 'shadowSoft', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on }), () => !!s.light.shadows);
  ui.toggle(g, 'Move with the camera', s.light, 'follow', on);
  g = ui.group(R.light, 'Edge light');
  // the colour presets as swatches; the three white ones that differ only in where the light comes from get a row of
  // their own, so a direction is not read as one more colour
  const DIRECTIONS = { 'Halo': 'Strong white light on both edges', 'One side': 'White light along one edge', 'From above': 'White light along the top' };
  const sw = ui.el('div', { class: 'swatches' });
  for (const name of Object.keys(TABLES.highlights).filter((n) => !(n in DIRECTIONS))) {
    const h = TABLES.highlights[name];
    // one dot: split diagonally when the preset has two colours, an empty ring for None
    const [a, b2] = [h.colorA, h.colorB];
    const dot = a || b2
      ? ui.el('i', { style: `background:${a && b2 && a !== b2 ? `linear-gradient(135deg, ${a} 50%, ${b2} 50%)` : a || b2}` })
      : ui.el('i', { class: 'none' });
    const b = ui.el('button', { type: 'button', title: name, onclick: () => { applyPreset(s.highlights, h); ctx.changed(); } }, [dot, ui.el('span', { text: name })]);
    ui.onRefresh(() => b.classList.toggle('on', isPreset(s.highlights, h)));
    sw.append(b);
  }
  g.append(sw);
  const dirs = Object.keys(DIRECTIONS).filter((n) => TABLES.highlights[n]);
  if (dirs.length) ui.buttons(g, dirs.map((name) => ({ label: name, title: DIRECTIONS[name], onClick: () => { applyPreset(s.highlights, TABLES.highlights[name]); ctx.changed(); }, isOn: () => isPreset(s.highlights, TABLES.highlights[name]) }))).classList.add('edge-dirs');
  ui.slider(g, 'Strength', s.highlights, 'amount', { min: 0, max: 2.5, step: 0.01, ...ui.pct, ...on });
  ui.slider(g, 'Width', s.highlights, 'width', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on });
  ui.slider(g, 'Shine', s.highlights, 'shine', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Glossy reflections of the main light' });
  let m = ui.more(R.light, 'More light');
  ui.color(m, 'Fill colour', s.light, 'fillColor', on);
  ui.slider(m, 'Ambient', s.light, 'ambient', { min: 0, max: 2, step: 0.01, ...ui.pct, ...on });
  ui.color(m, 'Ambient colour', s.light, 'ambientColor', on);
  ui.slider(m, 'Floor shadow', s.light, 'ground', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Adds a soft shadow under the character to the PNG' });
  ui.color(m, 'Edge colour 1', s.highlights, 'colorA', on);
  ui.slider(m, 'Edge 1 strength', s.highlights, 'strengthA', { min: 0, max: 4, step: 0.01, ...ui.pct, ...on });
  ui.slider(m, 'Edge 1 angle', s.highlights, 'angleA', { min: 0, max: 360, step: 1, unit: '°', ...on });
  ui.color(m, 'Edge colour 2', s.highlights, 'colorB', on);
  ui.slider(m, 'Edge 2 strength', s.highlights, 'strengthB', { min: 0, max: 4, step: 0.01, ...ui.pct, ...on });
  ui.slider(m, 'Edge 2 angle', s.highlights, 'angleB', { min: 0, max: 360, step: 1, unit: '°', ...on });
  ui.slider(m, 'Shine bands', s.highlights, 'gameShine', { min: 0, max: 10, step: 0.1, ...on, title: 'ZZZ: the painted shine bands on hair and clothes (1 is the game, higher fills the whole band)' });
  ui.slider(m, 'Edge line', s.highlights, 'gameEdge', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'ZZZ: a thin light line round the outline, in each part\'s own rim colour' });

  /* ===== Color (looks) ===== */
  untilSkin(ui.header(L.look, 'Colour', { count: Object.keys(TABLES.looks).length }), ui.tiles(L.look, Object.keys(TABLES.looks).map((name) => ({ name, media: previewCanvas('look', name) })), {
    onPick: (name) => { applyLook(s, name); ctx.changed(); },
    isActive: (name) => isLook(s, name),
  }), 'colour looks');
  const lookHead = ui.header(R.look, 'Colour', { action: ui.el('button', { type: 'button', text: 'Reset', title: 'Reset the colour', onclick: () => { merge(s.grade, clone(DEFAULTS.grade)); ctx.changed(); } }) });
  ui.onRefresh(() => lookHead.setTitle(Object.keys(TABLES.looks).find((n) => isLook(s, n)) || 'Custom look'));
  ui.showWhen(ui.note(R.look, 'In videos this colours the scene too.'), () => S.mode === 'video');
  g = ui.group(R.look, 'Colour');
  ui.slider(g, 'Brightness', s.grade, 'exposure', { min: -2, max: 2, step: 0.05, unit: ' EV', ...on, title: 'In camera stops: +1 is twice as bright' });
  ui.slider(g, 'Contrast', s.grade, 'contrast', { min: 0.6, max: 1.5, step: 0.01, ...ui.pct, ...on });
  ui.slider(g, 'Saturation', s.grade, 'saturation', { min: 0, max: 2, step: 0.01, ...ui.pct, ...on });
  ui.slider(g, 'Warmth', s.grade, 'temperature', { min: -1, max: 1, step: 0.01, ...ui.pct, ...on });
  ui.buttons(g, [{ label: 'Auto exposure', onClick: () => ctx.autoExposure?.(), title: 'Measures the character again and brings the exposure down while it clips to white' }]);
  m = ui.more(R.look, 'Film and tint');
  ui.select(m, 'Film response', s.grade, 'tone', [['neutral', 'Neutral', 'True colours'], ['aces', 'Punchy film'], ['agx', 'Soft film'], ['deadlock', 'Deadlock', 'The game\'s own curve'], ['none', 'None']], on);
  ui.slider(m, 'Green / pink', s.grade, 'tint', { min: -1, max: 1, step: 0.01, ...ui.pct, ...on });
  ui.slider(m, 'Bleach bypass', s.grade, 'bleach', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Drains colour and hardens contrast' });
  ui.slider(m, 'Split toning', s.grade, 'split', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Tints dark and bright areas with two colours' });
  ui.color(m, 'Dark areas', s.grade, 'shadowTint', on);
  ui.color(m, 'Bright areas', s.grade, 'highlightTint', on);

  /* ===== Effects ===== */
  untilSkin(ui.header(L.finish, 'Effects', { count: Object.keys(TABLES.effects).length }), ui.tiles(L.finish, Object.keys(TABLES.effects).map((name) => ({ name, desc: FINISH_INFO[name], media: previewCanvas('finish', name) })), {
    onPick: (name) => { applyPreset(s.fx, TABLES.effects[name]); ctx.changed(); },
    isActive: (name) => isPreset(s.fx, TABLES.effects[name]),
  }), 'effects');
  const finishHead = ui.header(R.finish, 'Effects', { action: ui.el('button', { type: 'button', text: 'Reset', title: 'Reset the effects', onclick: () => { merge(s.fx, clone(DEFAULTS.fx)); ctx.changed(); } }) });
  ui.onRefresh(() => finishHead.setTitle(Object.keys(TABLES.effects).find((n) => isPreset(s.fx, TABLES.effects[n])) || 'Custom effects'));
  ui.showWhen(ui.note(R.finish, 'Whole frame effects cover the scene too.'), () => S.mode === 'video');
  g = ui.group(R.finish, 'Fine-tune');
  ui.slider(g, 'Soft glow', s.fx, 'bloom', { min: 0, max: 1.5, step: 0.01, ...ui.pct, ...on, title: 'Bright areas bleed softly into their surroundings' });
  ui.slider(g, 'Soft focus', s.fx, 'mist', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'A gentle haze, like a diffusion filter' });
  ui.slider(g, 'Detail', s.fx, 'detail', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Sharpens the texture and adds local contrast' });
  ui.slider(g, 'Grain', s.fx, 'grain', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on });
  ui.slider(g, 'Fade', s.fx, 'fade', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Lifts the blacks a little' });
  ui.slider(g, 'Colour fringe', s.fx, 'fringe', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Slight colour separation toward the edges' });
  g = ui.group(R.finish, 'Whole frame');
  ui.showWhen(g, () => S.mode === 'video'); // they only ever draw over a video's scene
  ui.showWhen(ui.note(g, 'These only show on videos with a scene.'), () => s.video.background === 'none');
  ui.slider(g, 'Halation', s.fx, 'halation', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Bright lights bleed a warm red glow, as on film' });
  ui.slider(g, 'Lens streaks', s.fx, 'streak', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Long thin blue lines through bright spots' });
  ui.slider(g, 'Light leak', s.fx, 'leak', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Warm light spilling in from the edge of the frame' });
  ui.slider(g, 'Cinema bars', s.fx, 'bars', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Black bars that crop the frame toward 2.39 : 1' });
  ui.slider(g, 'Tape', s.fx, 'scan', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on, title: 'Scan lines and colour bleed, like an old video tape' });
  m = ui.more(R.finish, 'Outline and glow');
  ui.slider(m, 'Outline', s.fx, 'outline', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on });
  ui.color(m, 'Outline colour', s.fx, 'outlineColor', on);
  ui.slider(m, 'Outer glow', s.fx, 'glow', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on });
  ui.slider(m, 'Glow size', s.fx, 'glowSize', { min: 0, max: 1, step: 0.01, ...ui.pct, ...on });
  ui.color(m, 'Glow colour', s.fx, 'glowColor', on);
  m = ui.more(R.finish, 'Quality and reset');
  ui.slider(m, 'Glow starts at', s.fx, 'bloomThreshold', { min: 0, max: 2, step: 0.01, ...ui.pct, ...on, title: 'Lower makes more of the picture glow' });
  ui.select(m, 'Preview', s.quality, 'samples', [[64, 'Fast'], [192, 'Balanced'], [512, 'Fine']], on);
  ui.buttons(m, [{ label: 'Reset every setting', onClick: () => { merge(s, clone(DEFAULTS)); ctx.layout(); ctx.changed(); } }]);

  /* ===== Video / Map / Camera path / Thumbnail: mount points ===== */
  ui.header(R.motion, 'Animation');
  ui.header(L.thumb, 'Layers');

  /* ===== Export (under the right panel) ===== */
  // what the PNG will be (size, quality, trim) as labelled boxes, then the main action, then the other exports
  const bar = $('export-bar');
  const quiet = () => { saveSettings(s); pushQuiet(); };
  // size and quality: one under the other, or side by side when the window is short (picture.css)
  const pair = ui.el('div', { class: 'ex-pair' });
  bar.append(pair);
  ui.select(pair, 'Size', s.export, 'size', [
    ['1920x1080', '1920 × 1080', 'HD'], ['2560x1440', '2560 × 1440', '2K'], ['3840x2160', '3840 × 2160', '4K'], ['1280x720', '1280 × 720'], '-',
    ['1080x1080', '1080 × 1080', 'Square'], ['2160x2160', '2160 × 2160', 'Square'], ['1080x1350', '1080 × 1350', '4:5'], ['1080x1920', '1080 × 1920', 'Story'],
  ], { onChange: () => { ctx.layout(); quiet(); ctx.touchPreviews(); ctx.updateReadout(); }, title: 'Picture size' });
  ui.select(pair, 'Quality', s.export, 'samples', [[128, 'Draft', 'Fast'], [512, 'High'], [1536, 'Best', 'Slow']], { onChange: quiet, title: 'How clean the light is. Higher takes longer' });
  ui.toggle(bar, 'Trim empty space', s.export, 'trim', { onChange: quiet, title: 'Crops the PNG tightly around the character' });
  // the main action alone on its row, the two others share the row under it
  ui.buttons(bar, [
    { label: 'Export picture', primary: true, icon: 'image-down', onClick: () => ctx.exportPicture(), ref: (b) => { b.id = 'btn-export'; }, title: 'Renders the picture as a PNG (Ctrl E)' },
  ]);
  ui.buttons(bar, [
    { label: 'All poses…', onClick: () => ctx.exportBatch(), ref: (b) => { b.id = 'btn-batch'; }, title: 'Export all poses\nRenders every pose shown in the list, at its best frame, into a folder you pick' },
    { label: 'Turntable…', onClick: () => ctx.openTurntable(), ref: (b) => { b.id = 'btn-turntable'; }, title: 'Turntable\nA looping video of the camera going once around the character (MP4, MOV or GIF)' },
    { label: 'Thumbnail', onClick: () => setMode('thumbnail'), title: 'Make thumbnail\nPut this pose and camera into the thumbnail template' },
  ]);
  // one export at a time: the buttons wait, the progress is on the picture
  ctx.on('exporting', (on) => { for (const b of bar.querySelectorAll('button, input, select')) b.disabled = on; });
}
// size / quality / trim are not part of the look: no undo step, no preview refresh
function pushQuiet() { ctx.engine?.setSettings(JSON.stringify(settings)); }

/* ------------------------------------------------------------ parts and forms */

export function buildPartsList() {
  const wrap = $('parts-list');
  wrap.replaceChildren();
  if (S.parts.length) wrap.append(ui.el('h4', { text: 'Parts' }));
  S.parts.forEach((p, i) => {
    const cb = ui.el('input', { type: 'checkbox', class: 'switch', 'aria-label': 'Show ' + p.name, title: 'Show or hide this part' });
    cb.checked = p.visible;
    cb.addEventListener('change', () => { p.visible = cb.checked; row.classList.toggle('off', !cb.checked); ctx.engine.setPartShown(i, cb.checked); ctx.emit('pose'); ctx.touchPreviews(); });
    // the mode the part draws with now (the model's own, a see-through texture makes it a cut-out), as 1.2.7 listed it
    const now = ctx.engine.partAlpha?.(i);
    if (now && p.cutoff == null) p.cutoff = now.cutoff;
    const alpha = ui.el('select', { title: 'How see-through parts are drawn' }, [['opaque', 'Solid'], ['cutout', 'Cut-out'], ['blend', 'Blend']].map(([v, t]) => ui.el('option', { value: v, text: t })));
    alpha.value = p.alpha || now?.mode || 'opaque';
    alpha.addEventListener('change', () => { p.alpha = alpha.value; ctx.engine.setPartAlpha(i, alpha.value, alpha.value === 'cutout' ? p.cutoff ?? undefined : undefined); ctx.engine.invalidate(); ctx.touchPreviews(); });
    // a box like every other control: the name, how it is drawn, and a switch to show it
    const name = ui.el('span', { class: 'lbl', title: p.name }, [p.name, p.effect ? ui.el('small', { text: 'Effect' }) : null]);
    const row = ui.el('div', { class: 'ctl box pick part' + (p.visible ? '' : ' off') }, [name, alpha, cb]);
    wrap.append(row);
  });
}
ctx.buildPartsList = buildPartsList;
