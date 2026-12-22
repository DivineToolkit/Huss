// Per-skin pose memory: the clip and moment, sliders, joint turns, expression, hands, camera and framing are saved with
// the skin's own settings (settings.js skinPart) and come back when the skin is opened again.
//
//   saved block (skin.<key>.pose): { model, clip, time, adjust, tweaks, morphs, look, camera: { eye, target }, framing, angle }
//   Old saves have no `pose`: the skin opens on its usual first pose.
import { ctx } from './core.js';
import { settings, saveSettings, flushSettings, poseHook } from './settings.js';
import { selectAnimation } from './poses.js';

const S = ctx.state;

poseHook.save = () => {
  const e = ctx.engine;
  if (!e || !S.loaded || poseHook.hold) return null;
  const clip = S.clips[S.clipIndex];
  return {
    model: String(S.modelId ?? ''),
    clip: clip ? clip.name : null,
    time: +S.time.toFixed(4),
    adjust: { ...S.adjust },
    tweaks: e.tweaks(),
    morphs: e.morphs(),
    look: JSON.parse(JSON.stringify(S.look)),
    camera: e.camera(),
    framing: S.framing,
    angle: S.angle,
  };
};

/** Any change of the pose saves it 600 ms later (the settings store debounces again). */
let timer = 0;
const later = () => { if (poseHook.hold || !S.loaded) return; clearTimeout(timer); timer = setTimeout(() => saveSettings(settings), 600); };
ctx.on('pose', later);
ctx.on('settings', later);
window.addEventListener('pagehide', () => { if (!S.loaded || poseHook.hold) return; saveSettings(settings); flushSettings(); });

/** loadModel is about to run: nothing of the old pose may be written under the new skin. */
ctx.holdPose = () => { poseHook.hold = true; };
ctx.releasePose = () => { poseHook.hold = false; };

/** loadModel is done: puts the saved pose back (when this skin had one for this model) and starts the undo list. */
ctx.restoreSkinPose = () => {
  const p = poseHook.saved;
  poseHook.saved = null;
  const e = ctx.engine;
  S.look = { expression: null, hands: { left: null, right: null } };
  try {
    if (p && e && String(p.model) === String(S.modelId)) {
      const i = S.clips.findIndex((c) => c.name === p.clip);
      if (p.clip === null) selectAnimation(-1);
      else if (i >= 0) selectAnimation(i, Math.min(Math.max(+p.time || 0, 0), S.clips[i].duration));
      if (p.adjust) { Object.assign(S.adjust, p.adjust); e.setAdjust(S.adjust); }
      if (p.tweaks) e.setTweaks(p.tweaks);
      if (p.morphs) e.setMorphs(p.morphs);
      if (p.look) S.look = { expression: p.look.expression ?? null, hands: { left: p.look.hands?.left ?? null, right: p.look.hands?.right ?? null } };
      if (p.camera?.eye && p.camera?.target) e.setCamera(...p.camera.eye, ...p.camera.target);
      if (p.framing) S.framing = p.framing;
      S.angle = p.angle ?? null;
      e.invalidate();
      ctx.emit('pose');
      ctx.syncTimeline?.(true);
      ctx.touchPreviews?.();
      ctx.generateStripSoon?.();
      ctx.overlayDirty = true;
    }
  } catch (err) { console.warn('restore pose', err); }
  poseHook.hold = false;
  ctx.resetHistory?.();
};
