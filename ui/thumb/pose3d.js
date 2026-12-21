// Posing a thumbnail's character in the live 3D view, without leaving Thumbnail mode. The thumbnail steps aside,
// the 3D view (#frame) comes back in the shape of the shot, the Pose list shows on the left and the pose sliders on
// the right, and the export bar becomes "Use this view" / "Cancel". Esc cancels, Enter uses the view.
//
//   const p = openPose3D(ctx, { size: [w, h], title, view, look, keep, onUse(view), onCancel() });
//   p.close()  // the same as Cancel (the editor closing, or leaving Thumbnail mode)
//
// size   the shape of the render the view becomes (the 3D view is framed to it).
// view   where to start: { eye, target, clip, time, adjust, tweaks } (as captured), or null for the 3D view as it is.
//        Joints can be turned here too ("Edit on picture"): the turns are kept in the view as `tweaks`.
// look   settings JSON to show while posing (e.g. the Showcase's warm studio light), or null.
// keep   true: the 3D view keeps the new pose and camera afterwards (the template's character is the 3D view);
//        false: the 3D view goes back to what it was, the pose lives only in the thumbnail.
// onUse(view) gets the view as it was when "Use this view" was pressed (after the 3D view is put back).

import * as ui from '../app/ui.js';

const FRAMINGS = [['Full body', 'Full'], ['Waist up', 'Waist'], ['Bust', 'Bust'], ['Close-up', 'Face']];
let current = null;
let onPose = null, listening = false; // the pose changed (another animation, another frame): the Frame slider follows

/** What the 3D view shows now, as a view a shot can keep. */
export function captureView(ctx) {
  const S = ctx.state, cam = ctx.engine.camera();
  return {
    eye: Array.from(cam.eye), target: Array.from(cam.target), fov: cam.fov,
    clip: S.clipIndex, time: S.time, adjust: { ...S.adjust }, parts: (S.parts || []).map((p) => !!p.visible),
    tweaks: ctx.engine.tweaks?.() ?? '{}',
  };
}

export const posing = () => !!current;

export function openPose3D(ctx, opts = {}) {
  current?.close();
  const S = ctx.state, engine = ctx.engine;
  const $ = (id) => document.getElementById(id);
  const L = ctx.panes?.left || {}, R = ctx.panes?.right || {};
  const before = { view: captureView(ctx), settings: engine.getSettings(), framing: S.framing, angle: S.angle };
  const exportSize = ctx.exportSize;
  const [w, h] = opts.size || [1920, 1080];

  // the shot's pose and camera in the 3D view
  const v = opts.view;
  if (v) {
    ctx.selectAnimation(v.clip ?? -1, v.time ?? 0);
    Object.assign(S.adjust, v.adjust || {});
    engine.setAdjust(S.adjust);
    if (v.tweaks != null) engine.setTweaks?.(v.tweaks);
    engine.setCamera(...v.eye, ...v.target);
  }
  if (opts.look) engine.setSettings(opts.look);
  S.angle = null;

  /* ----- the screen: the 3D view in the shot's shape, the pose tools beside it ----- */
  document.body.classList.add('thumb-posing');
  ctx.exportSize = () => [w, h];
  $('thumb-host').hidden = true;
  $('frame').hidden = false;
  for (const p of Object.values(L)) p.hidden = p !== L.pose;
  for (const p of Object.values(R)) p.hidden = p !== R.pose;
  $('left-body').scrollTop = 0; $('right-body').scrollTop = 0;

  // over the pose list: what is being posed, and the framing buttons
  const top = ui.el('div', { class: 'tp-head' });
  const head = ui.el('h2', {}, [ui.el('span', { text: opts.title || 'Pose the character' })]);
  top.append(head);
  const live = new Set();
  // which framing is lit: none while the shot's own camera shows (it was framed by hand), or when the 3D view's
  // framing is not one of these four (the wide one); the shot's camera only moves when one is pressed
  let framing = v ? null : S.framing;
  ui.collect(live, () => {
    ui.buttons(top, FRAMINGS.map(([kind, label]) => ({
      label, title: kind, isOn: () => framing === kind,
      onClick: () => { ctx.frameShot(kind); framing = kind; live.forEach((f) => f()); },
    })), { seg: true });
    // where in the animation the pose is taken (the timeline is not shown in Thumbnail mode)
    const dur = () => S.clips?.[S.clipIndex]?.duration || 0;
    const at = { v: 0 };
    const frameRow = ui.slider(top, 'Frame', at, 'v', {
      min: 0, max: 1, step: 0.001, format: (v) => (v * dur()).toFixed(2) + ' s',
      onChange: (v) => ctx.setTime(v * dur()), title: 'Where in the animation the pose is taken',
    });
    const follow = () => { at.v = dur() ? S.time / dur() : 0; frameRow.hidden = !dur(); };
    live.add(follow);
    onPose = () => live.forEach((f) => f());
  });
  if (!listening) { listening = true; ctx.on('pose', () => onPose?.()); }
  live.forEach((f) => f());
  L.pose?.prepend(top);

  // on the picture's bottom edge: how to move the camera (it fades once the view is first moved)
  const hint = ui.el('div', { class: 'tp-hint' }, [ui.el('span', { text: 'Drag to turn  ·  Right-drag to move  ·  Scroll to zoom' })]);
  $('frame').append(hint);
  const quiet = () => hint.classList.add('done');
  $('frame').addEventListener('pointerdown', quiet, { once: true });
  $('frame').addEventListener('wheel', quiet, { once: true, passive: true });

  // the export bar: Use this view / Cancel
  const bar = $('export-bar-thumb');
  const kept = [...bar.childNodes];
  bar.replaceChildren();
  ui.buttons(bar, [{ label: 'Use this view', primary: true, icon: 'check', onClick: () => use(), title: 'Use this view (Enter)' }]);
  ui.buttons(bar, [{ label: 'Cancel', onClick: () => cancel(), title: 'Cancel (Esc)' }]);

  ctx.layout();
  engine.invalidate?.();
  ui.refreshAll();

  // the app's render loop rests in Thumbnail mode: this one draws the 3D view meanwhile
  let raf = 0, last = performance.now(), closed = false;
  const tick = (now) => {
    raf = requestAnimationFrame(tick);
    const ms = now - last;
    last = now;
    if (document.hidden) return;
    try {
      if (engine.render(!!S.orbiting, false)) {
        engine.tuneBatch?.(ms);
        const s = engine.samples();
        $('progress').classList.toggle('done', s.samples >= s.target);
        $('progress-bar').style.width = engine.progress() * 100 + '%';
      }
    } catch (err) { console.error('render', err); }
    // the joint dots (Edit on picture): the app's own loop, which draws them in Picture mode, rests here
    if (ctx.overlayDirty) ctx.drawOverlay?.();
  };
  raf = requestAnimationFrame(tick);

  const onKey = (e) => {
    const t = e.target;
    const typing = (t instanceof HTMLInputElement && !['range', 'checkbox'].includes(t.type)) || t instanceof HTMLTextAreaElement || t instanceof HTMLSelectElement;
    if (typing || document.querySelector('.wn-veil:not([hidden])')) return;
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); cancel(); }
    else if (e.key === 'Enter' && !(t instanceof HTMLButtonElement)) { e.preventDefault(); e.stopPropagation(); use(); }
  };
  document.addEventListener('keydown', onKey, true);

  function exit(restore) {
    if (closed) return;
    closed = true;
    current = null;
    cancelAnimationFrame(raf);
    document.removeEventListener('keydown', onKey, true);
    if (S.poseMode) ctx.setPoseMode(false);
    ctx.drawOverlay?.(); // clears the dots
    ctx.exportSize = exportSize;
    if (restore) {
      engine.setSettings(before.settings);
      const b = before.view;
      ctx.selectAnimation(b.clip ?? -1, b.time ?? 0);
      Object.assign(S.adjust, b.adjust);
      engine.setAdjust(S.adjust);
      engine.setTweaks?.(b.tweaks ?? '{}');
      engine.setCamera(...b.eye, ...b.target);
      S.framing = before.framing; S.angle = before.angle;
    } else if (opts.look) engine.setSettings(before.settings);
    document.body.classList.remove('thumb-posing');
    top.remove(); hint.remove(); $('frame').removeEventListener('pointerdown', quiet); $('frame').removeEventListener('wheel', quiet); live.clear(); onPose = null;
    bar.replaceChildren(...kept);
    const thumb = S.mode === 'thumbnail';
    $('thumb-host').hidden = !thumb;
    $('frame').hidden = thumb;
    if (thumb) ctx.showTool('thumb');
    ctx.layout();
    engine.invalidate?.();
    ui.refreshAll();
  }
  function use() {
    if (closed) return;
    const view = captureView(ctx);
    exit(!opts.keep);
    opts.onUse?.(view);
  }
  function cancel() {
    if (closed) return;
    exit(true);
    opts.onCancel?.();
  }
  current = { close: cancel };
  return current;
}
