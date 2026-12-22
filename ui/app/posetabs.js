// The "Adjust pose" panel (right, Pose tool): Body | Hands | Face tabs, the Edited chip with Reset, mirror arms and
// a joint finder. Body keeps the old sliders; Hands and Face drive ctx.hands / ctx.face (every call there is one undo
// step and is saved with the skin). Tabs with nothing to drive on this model are not shown.
import { ctx, $ } from './core.js';
import * as ui from './ui.js';
import { icon } from './icons.js';
import { pushAdjust, lookAtCamera } from './poses.js';

const S = ctx.state;
const tab = { v: 'body', side: 'both', q: '' };
const HAND_ICON = { relaxed: 'hand-relaxed', open: 'hand-open', fist: 'hand-fist', grip: 'hand-grip', point: 'hand-point', peace: 'hand-peace' };
const FACE_ICON = { animation: 'clapperboard', neutral: 'face-neutral', smile: 'face-smile', happy: 'face-happy', beaming: 'face-beaming', angry: 'face-angry', sad: 'face-sad', surprised: 'face-surprised', serious: 'face-serious', closed: 'face-closed', wink: 'face-wink' };

/** Is anything about the pose changed from what the animation does? */
export function poseEdited() {
  if (!S.loaded || !ctx.engine) return false;
  const e = ctx.engine;
  if (Object.values(S.adjust).some((v) => Math.abs(v) > 1e-6)) return true;
  if (S.look.expression) return true;
  try {
    if (Object.keys(JSON.parse(e.morphs() || '{}')).length) return true;
    const t = JSON.parse(e.tweaks() || '{}');
    if (Object.values(t).some((q) => Math.abs(q[3]) < 0.99999)) return true;
  } catch { /* an old engine */ }
  return false;
}

/** Back to what the animation does: sliders, joint turns, hands and the face. One undo step. */
export function resetAll() {
  if (!S.loaded) return;
  for (const k of Object.keys(S.adjust)) S.adjust[k] = 0;
  ctx.engine.clearTweak(-1);
  if (S.selectedBone >= 0) ctx.engine.beginTweak(S.selectedBone);
  S.look.hands = { left: null, right: null };
  if (ctx.face?.available()) ctx.face.set('animation'); else S.look.expression = null;
  ctx.engine.setAdjust(S.adjust);
  ctx.engine.invalidate();
  ui.refreshAll();
  pushAdjust();
}

function mirrorArms() {
  const a = S.adjust;
  for (const k of ['ArmRaise', 'ArmFwd', 'Elbow']) { const t = a['l' + k]; a['l' + k] = a['r' + k]; a['r' + k] = t; }
  ui.refreshAll();
  pushAdjust();
}

/** A grid of boxed tiles: items [{ id, label, ic }]; one is lit by isOn(id). */
function tileGrid(host, items, { isOn, pick, cols = 3 }) {
  const grid = ui.el('div', { class: 'ptiles', style: `--cols:${cols}` });
  for (const it of items) {
    const b = ui.el('button', { type: 'button', class: 'ptile', title: it.title || it.label, 'aria-pressed': 'false', onclick: () => pick(it.id) }, [
      icon(it.ic, 20), ui.el('span', { text: it.label }),
    ]);
    ui.onRefresh(() => { const on = !!isOn(it.id); b.classList.toggle('on', on); b.setAttribute('aria-pressed', String(on)); });
    grid.append(b);
  }
  host.append(grid);
  return grid;
}

function jointFinder(g) {
  const input = ui.el('input', { type: 'text', placeholder: 'Find a joint', autocomplete: 'off', spellcheck: 'false', 'aria-label': 'Find a joint' });
  const box = ui.el('label', { class: 'search-box pfind' }, [icon('search', 16), input]);
  const list = ui.el('div', { class: 'jlist', role: 'listbox', 'aria-label': 'Joints' });
  g.append(box, list);
  let names = [], key = null;
  const draw = () => {
    const k = S.loaded ? S.modelId + '|' + S.root : null;
    if (k !== key) { key = k; try { names = k ? JSON.parse(ctx.engine.boneList()).map((b, i) => ({ i, n: b.n })) : []; } catch { names = []; } }
    const q = tab.q.trim().toLowerCase();
    const hit = names.filter((b) => !q || b.n.toLowerCase().includes(q));
    list.replaceChildren(...hit.slice(0, 200).map((b) => {
      const r = ui.el('button', { type: 'button', class: 'jrow', role: 'option', 'aria-selected': String(b.i === S.selectedBone), text: b.n, onclick: () => {
        if (!S.poseMode) ctx.setPoseMode(true);
        ctx.selectBone(b.i);
        ui.refreshAll();
      } });
      if (b.i === S.selectedBone) r.classList.add('on');
      return r;
    }));
    if (!hit.length) list.append(ui.el('div', { class: 'jnone', text: names.length ? 'No joint matches' : 'Open a skin to see its joints' }));
  };
  input.addEventListener('input', () => { tab.q = input.value; draw(); });
  input.addEventListener('keydown', (e) => { if (e.key === 'Escape' && input.value) { input.value = ''; tab.q = ''; draw(); e.stopPropagation(); } });
  ui.onRefresh(draw);
}

export function buildAdjustPanel(host) {
  const chip = ui.el('span', { class: 'edited', title: 'This pose has changes on top of the animation. They are kept for this skin.', hidden: true }, [ui.el('i'), 'Edited']);
  const reset = ui.el('button', { type: 'button', text: 'Reset', title: 'Back to the animation: clears sliders, joints, hands and face', onclick: resetAll });
  ui.header(host, 'Adjust pose', { action: ui.el('span', { class: 'hact' }, [chip, reset]) });
  ui.onRefresh(() => { const ed = poseEdited(); chip.hidden = !ed; reset.disabled = !ed; });
  ctx.on('pose', () => ui.refreshAll());

  const hasHands = () => S.loaded && !!ctx.hands?.available();
  const hasFace = () => S.loaded && !!ctx.face?.available();
  const tabs = ui.buttons(host, [
    { label: 'Body', onClick: () => setTab('body'), isOn: () => tab.v === 'body' },
    { label: 'Hands', onClick: () => setTab('hands'), isOn: () => tab.v === 'hands' },
    { label: 'Face', onClick: () => setTab('face'), isOn: () => tab.v === 'face' },
  ], { seg: true });
  tabs.classList.add('ptabs');
  const setTab = (v) => { tab.v = v; ui.refreshAll(); };
  ui.onRefresh(() => {
    if (tab.v === 'hands' && !hasHands()) tab.v = 'body';
    if (tab.v === 'face' && !hasFace()) tab.v = 'body';
    const [b, h, f] = tabs.children;
    h.hidden = !hasHands(); f.hidden = !hasFace();
    tabs.hidden = h.hidden && f.hidden; // only Body: no tab bar at all
    b.hidden = false;
  });
  const when = (node, v) => ui.showWhen(node, () => tab.v === v);

  /* ---- Body ---- */
  const adj = { onChange: pushAdjust };
  let g = ui.group(host, 'Head');
  ui.slider(g, 'Turn', S.adjust, 'headTurn', { min: -70, max: 70, step: 1, unit: '°', ...adj });
  ui.slider(g, 'Nod', S.adjust, 'headUp', { min: -40, max: 40, step: 1, unit: '°', ...adj, title: 'Up and down' });
  ui.slider(g, 'Tilt', S.adjust, 'headTilt', { min: -30, max: 30, step: 1, unit: '°', ...adj });
  ui.buttons(g, [
    { label: 'Face camera', onClick: lookAtCamera, title: 'Turns the head toward the camera' },
    { label: 'Reset head', onClick: () => { Object.assign(S.adjust, { headTurn: 0, headUp: 0, headTilt: 0 }); pushAdjust(); ui.refreshAll(); }, title: 'Puts the head back as the pose had it' },
  ]);
  when(g, 'body');
  g = ui.group(host, 'Body');
  ui.slider(g, 'Twist', S.adjust, 'bodyTwist', { min: -45, max: 45, step: 1, unit: '°', ...adj });
  ui.slider(g, 'Lean', S.adjust, 'bodyLean', { min: -30, max: 30, step: 1, unit: '°', ...adj, title: 'Forward and back' });
  ui.slider(g, 'Side bend', S.adjust, 'bodySide', { min: -30, max: 30, step: 1, unit: '°', ...adj });
  when(g, 'body');
  const armSide = { v: 'l' };
  const arms = (g = ui.group(host, 'Arms'));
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
  ui.buttons(g, [{ label: 'Swap arms', icon: 'flip-h', onClick: mirrorArms, title: 'Gives the left arm the right arm\u2019s sliders and the other way round' }]);
  ui.onRefresh(() => { arms.hidden = tab.v !== 'body' || (S.loaded && !ctx.engine?.hasArms()); });
  g = ui.group(host, 'Joints');
  ui.buttons(g, [
    { label: 'Edit on picture', onClick: () => ctx.setPoseMode(!S.poseMode), ref: (b) => { b.id = 'btn-pose'; }, isOn: () => S.poseMode, title: 'Shows the joints as dots on the character' },
    { label: 'Reset joint', onClick: () => { const i = S.selectedBone; if (S.loaded && i >= 0) { ctx.engine.clearTweak(i); ctx.engine.beginTweak(i); ctx.emit('pose'); ctx.recordHistory?.(); } }, title: 'Undoes the changes to the selected joint', ref: (b) => { ui.onRefresh(() => { b.disabled = !S.poseMode || S.selectedBone < 0; }); } },
  ]);
  g.append(ui.el('div', { id: 'bone-name', class: 'note', hidden: true })); // the picked joint (viewport.js selectBone)
  jointFinder(g);
  when(g, 'body');

  /* ---- Hands ---- */
  g = ui.group(host, 'Hand');
  ui.buttons(g, [
    { label: 'Left', onClick: () => { tab.side = 'left'; ui.refreshAll(); }, isOn: () => tab.side === 'left' },
    { label: 'Right', onClick: () => { tab.side = 'right'; ui.refreshAll(); }, isOn: () => tab.side === 'right' },
    { label: 'Both', onClick: () => { tab.side = 'both'; ui.refreshAll(); }, isOn: () => tab.side === 'both' },
  ], { seg: true });
  when(g, 'hands');
  g = ui.group(host, 'Preset');
  const handOn = (id) => { const c = ctx.hands.current(); return tab.side === 'both' ? c.left === id && c.right === id : c[tab.side] === id; };
  tileGrid(g, (ctx.hands?.presets || [{ id: 'relaxed', label: 'Relaxed' }, { id: 'open', label: 'Open' }, { id: 'fist', label: 'Fist' }, { id: 'grip', label: 'Grip' }, { id: 'point', label: 'Point' }, { id: 'peace', label: 'Peace' }])
    .map((p) => ({ id: p.id, label: p.label, ic: HAND_ICON[p.id] })), { isOn: handOn, pick: (id) => ctx.hands.apply(id, tab.side) });
  ui.buttons(g, [{ label: 'Reset hands', icon: 'rotate-ccw', onClick: () => ctx.hands.clear(tab.side), title: 'Puts the fingers back as the animation has them',
    ref: (b) => ui.onRefresh(() => { const c = ctx.hands?.current() || {}; b.disabled = tab.side === 'both' ? !(c.left || c.right) : !c[tab.side]; }) }]);
  when(g, 'hands');

  /* ---- Face ---- */
  g = ui.group(host, 'Expression');
  const faceHost = ui.el('div');
  g.append(faceHost);
  let faceKey = null;
  ui.onRefresh(() => { // the list depends on the model: build it again when another one is open
    const k = S.loaded ? S.modelId + '|' + S.root : null;
    if (k === faceKey) return;
    faceKey = k;
    faceHost.replaceChildren();
    const list = (k && ctx.face?.list()) || [];
    if (list.length) tileGrid(faceHost, list.map((x) => ({ id: x.id, label: x.label, ic: FACE_ICON[x.id] || 'face-neutral' })),
      { isOn: (id) => (ctx.face.current() || 'animation') === id, pick: (id) => ctx.face.set(id) });
  });
  when(g, 'face');
}
