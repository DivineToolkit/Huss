// Reference numbers for crates/huss-engine/tests/pose_parity.rs, produced by the 1.2.7 JavaScript itself.
//
// Run from a folder that has three@0.187.0 in node_modules, "type": "module" in package.json, and a copy of
// public/src/{character,skinfix,texmem,shots}.js (from the 1.2.7 source) in ./src:
//   node gen_pose_ref.mjs > pose_ref.json
// The rig, mesh and clips are synthetic and given in League file space (left-handed); the Rust test mirrors
// them into the shared model space the same way the League adapter does.
import * as THREE from 'three';
console.info = () => {}; // character.js logs normal repairs to stdout
import { Character } from './src/character.js';
import { SHOTS, shotCamera, HERO } from './src/shots.js';

let seed = 12345;
const rnd = () => { seed = (seed * 1103515245 + 12345) >>> 0; return seed / 4294967296; };
const smallQuat = (amt) => { const q = new THREE.Quaternion(rnd() - 0.5, rnd() - 0.5, rnd() - 0.5, amt).normalize(); return [q.x, q.y, q.z, q.w]; };

// ---------- skeleton (file space)
const J = (name, parent, t, r = [0, 0, 0, 1]) => ({ name, parent, t, r, s: [1, 1, 1] });
const joints = [
  J('Root', -1, [0, 0, 0]),
  J('C_Pelvis', 0, [0, 95, 0], smallQuat(8)),
  J('C_Spine1', 1, [0, 15, 0], smallQuat(8)),
  J('C_Spine2', 2, [0, 20, 2], smallQuat(8)),
  J('C_Neck', 3, [0, 30, 0], smallQuat(8)),
  J('C_Head', 4, [0, 12, 1], smallQuat(8)),
  J('L_Shoulder', 3, [15, 25, 0], smallQuat(6)),
  J('L_Elbow', 6, [25, 0, 0], smallQuat(6)),
  J('L_Hand', 7, [22, 0, 0], smallQuat(6)),
  J('R_Shoulder', 3, [-15, 25, 0], smallQuat(6)),
  J('R_Elbow', 9, [-25, 0, 0], smallQuat(6)),
  J('R_Hand', 10, [-22, 0, 0], smallQuat(6)),
  J('L_Hip', 1, [10, -5, 0], smallQuat(8)),
  J('L_Knee', 12, [0, -45, 0], smallQuat(8)),
  J('R_Hip', 1, [-10, -5, 0], smallQuat(8)),
  J('R_Knee', 14, [0, -45, 0], smallQuat(8)),
  J('Cape1', 3, [0, 20, -10], smallQuat(8)),
  J('Cape2', 16, [0, -25, 0], smallQuat(8)),
  J('Cape3', 17, [0, -25, 0], smallQuat(8)),
  J('Buffbone_Glb_Head', 0, [0, 180, 0]),
  J('Helper_Drv', 3, [5, 5, 5], smallQuat(4)),
  J('Point_Drv', 0, [0, 100, 0]),
];
joints.forEach((j, i) => { j.hash = (0x1000 + i * 7919) >>> 0; });

// ---------- mesh (file space): tubes skinned to bone chains
const pos = [], nor = [], wts = [], bix = [], idx = [], submeshes = [];
function tube(axis, from, to, rings, segs, radius, center, bonesAt, closed = true) {
  const start = pos.length / 3;
  for (let r = 0; r < rings; r++) {
    const k = r / (rings - 1), along = from + (to - from) * k;
    const [ba, bb, w] = bonesAt(k);
    for (let s = 0; s < segs; s++) {
      const a = (s / segs) * Math.PI * 2, c = Math.cos(a) * radius, d = Math.sin(a) * radius;
      let p, n;
      if (axis === 'y') { p = [center[0] + c, along, center[2] + d]; n = [Math.cos(a), 0, Math.sin(a)]; }
      else { p = [along, center[1] + c, center[2] + d]; n = [0, Math.cos(a), Math.sin(a)]; }
      pos.push(...p); nor.push(...n);
      bix.push(ba, bb, 0, 0); wts.push(1 - w, w, 0, 0);
    }
  }
  for (let r = 0; r + 1 < rings; r++) {
    for (let s = 0; s < (closed ? segs : segs - 1); s++) {
      const a = start + r * segs + s, b = start + r * segs + ((s + 1) % segs), c = a + segs, d = b + segs;
      idx.push(a, c, b, b, c, d);
    }
  }
}
const chain = (list) => (k) => { const x = k * (list.length - 1), i = Math.min(list.length - 2, Math.floor(x)); return [list[i], list[i + 1], x - i]; };
function part(name, build) {
  const sv = pos.length / 3, si = idx.length;
  build();
  submeshes.push({ name, startVertex: sv, vertexCount: pos.length / 3 - sv, startIndex: si, indexCount: idx.length - si });
}
part('Body', () => {
  tube('y', 60, 195, 28, 16, 13, [0, 0, 1], chain([1, 2, 3, 4, 5]));
  tube('y', 5, 92, 14, 12, 6, [10, 0, 0], chain([13, 12]));
  tube('y', 5, 92, 14, 12, 6, [-10, 0, 0], chain([15, 14]));
});
part('Arms', () => {
  tube('x', 16, 80, 12, 10, 4, [0, 150, 0], chain([6, 7, 8]));
  tube('x', -16, -80, 12, 10, 4, [0, 150, 0], chain([9, 10, 11]));
});
part('Cape', () => tube('y', 155, 95, 10, 4, 9, [0, 0, -12], chain([16, 17, 18]), false));
part('recall_fx', () => tube('y', 200, 230, 3, 6, 30, [0, 0, 0], chain([0, 0])));

const vertexCount = pos.length / 3;
const skn = { vertexCount, positions: new Float32Array(pos), normals: new Float32Array(nor), uvs: new Float32Array(vertexCount * 2), indices: new Uint32Array(idx), submeshes, boneIndices: new Uint16Array(bix), weights: new Float32Array(wts) };

// ---------- clips (file space), linear: lerp T/S, nlerp R on the short way
function makeClip(duration, tracks) {
  const seg = (times, t) => {
    const n = times.length;
    if (n === 1 || t <= times[0]) return [0, 0, 0];
    if (t >= times[n - 1]) return [n - 1, n - 1, 0];
    let i = 0; while (times[i + 1] <= t) i++;
    return [i, i + 1, (t - times[i]) / (times[i + 1] - times[i])];
  };
  return {
    duration, fps: 30, hashes: new Uint32Array(tracks.map((t) => t.hash)), tracks,
    sample(k, time, T, R, S) {
      const tr = tracks[k]; let mask = 0;
      const t = Math.min(Math.max(time, 0), duration);
      if (tr.t) { const [a, b, f] = seg(tr.t.times, t); for (let c = 0; c < 3; c++) T[c] = tr.t.values[a][c] + (tr.t.values[b][c] - tr.t.values[a][c]) * f; mask |= 1; }
      if (tr.r) {
        const [a, b, f] = seg(tr.r.times, t); const qa = tr.r.values[a]; let qb = tr.r.values[b];
        if (qa[0] * qb[0] + qa[1] * qb[1] + qa[2] * qb[2] + qa[3] * qb[3] < 0) qb = qb.map((x) => -x);
        const q = qa.map((x, c) => x + (qb[c] - x) * f), l = Math.hypot(...q);
        for (let c = 0; c < 4; c++) R[c] = q[c] / l; mask |= 2;
      }
      if (tr.s) { const [a, b, f] = seg(tr.s.times, t); for (let c = 0; c < 3; c++) S[c] = tr.s.values[a][c] + (tr.s.values[b][c] - tr.s.values[a][c]) * f; mask |= 4; }
      return mask;
    },
  };
}
const rotTrack = (bone, n, amt, dur) => ({ hash: joints[bone].hash, r: { times: Array.from({ length: n }, (_, i) => (dur * i) / (n - 1)), values: Array.from({ length: n }, () => { const q = new THREE.Quaternion().fromArray(joints[bone].r).multiply(new THREE.Quaternion().fromArray(smallQuat(amt))); return [q.x, q.y, q.z, q.w]; }) } });
const clipA = makeClip(2, [
  { hash: joints[1].hash, t: { times: [0, 1, 2], values: [[0, 95, 0], [3, 92, 1], [0, 95, 0]] } },
  rotTrack(2, 5, 4, 2), rotTrack(3, 5, 4, 2), rotTrack(5, 4, 3, 2), rotTrack(6, 6, 2, 2), rotTrack(7, 6, 2, 2), rotTrack(9, 6, 2, 2), rotTrack(10, 3, 2, 2),
  rotTrack(13, 3, 3, 2), rotTrack(16, 3, 3, 2),
  { hash: joints[4].hash, s: { times: [0, 2], values: [[1, 1, 1], [1.1, 0.95, 1]] } },
  { hash: 0xdeadbeef, t: { times: [0], values: [[1, 2, 3]] } },
]);
const clipB = makeClip(1.5, [rotTrack(2, 4, 3, 1.5), rotTrack(5, 4, 2, 1.5), rotTrack(6, 4, 1.5, 1.5), rotTrack(12, 3, 2, 1.5)]);
const clips = { A: clipA, B: clipB };

// ---------- runs
const worlds = (ch) => ch.bones.map((b) => b.matrixWorld.elements.slice());
const box = (b) => [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z];
const lm = (L) => ({ ...L, center: [L.center.x, L.center.z], head: [L.head.x, L.head.y, L.head.z] });
function make(skl, lit = false) {
  return new Character({ skn: { ...skn, positions: skn.positions.slice(), normals: skn.normals.slice(), indices: skn.indices.slice() }, skl, textureFor: () => null, hidden: [], lit });
}
const skl = { joints, influences: joints.map((_, i) => i), legacy: false, driven: [] };
const out = { joints, skn: { positions: [...skn.positions], normals: [...skn.normals], indices: [...skn.indices], boneIndices: [...skn.boneIndices], weights: [...skn.weights], submeshes }, clips: {} };
for (const [k, c] of Object.entries(clips)) out.clips[k] = { duration: c.duration, tracks: c.tracks };

const ch = make(skl);
out.bind = { world: worlds(ch), inverse: ch.skeleton.boneInverses.map((m) => m.elements.slice()), height: ch.height, radius: ch.radius,
  head: ch.bones.indexOf(ch.headBone), chest: ch.bones.indexOf(ch.chestBone), pelvis: ch.bones.indexOf(ch.pelvisBone), neck: ch.bones.indexOf(ch.neckBone),
  spine: ch.spineBones.map((b) => ch.bones.indexOf(b)), arms: ['L', 'R'].map((s) => ['shoulder', 'elbow', 'hand'].map((k) => ch.bones.indexOf(ch.arms[s][k]))), flat: !!ch.torso,
  bounds: box(ch.poseBounds()), stress: ch.poseStress(), landmarks: lm(ch.landmarks()) };

ch.poseFrom(clipA, 0.7);
out.sampled = { world: worlds(ch), stress: ch.poseStress(), bounds: box(ch.poseBounds()), landmarks: lm(ch.landmarks()) };
ch.poseFrom(clipA, 0.7, { clip: clipB, time: 0.3, weight: 0.4 });
out.blend = { world: worlds(ch) };

const adjust = { headTurn: 0.3, headNod: -0.2, headTilt: 0.1, bodyTwist: 0.25, bodyLean: 0.15, bodySide: -0.1, lArmRaise: 0.5, lArmFwd: 0.3, lElbow: 0.6, rArmRaise: -0.4, rArmFwd: 0.2, rElbow: 0.5 };
const tweakQ = new THREE.Quaternion().fromArray(smallQuat(3));
Object.assign(ch.adjust, adjust);
ch.tweaks.set(7, tweakQ.clone());
ch.clip = clipA; ch.time = 1.1;
ch.applyPose();
out.adjusted = { adjust, tweak: [7, tweakQ.toArray()], world: worlds(ch), stress: ch.poseStress(), bounds: box(ch.poseBounds()), landmarks: lm(ch.landmarks()) };
ch.refine(1);
out.adjusted.refined = { pos: [...ch.finePos.array], nor: [...ch.fineNor.array] };
ch.refine(0.5);
out.adjusted.refinedHalf = { pos: [...ch.finePos.array] };
const aimPoint = new THREE.Vector3(50, 170, 300);
out.adjusted.aim = { point: aimPoint.toArray(), result: ch.aimHeadAt(aimPoint) };

// gizmo: begin, change the local rotation, commit
ch.beginTweak(3);
const gq = ch.bones[3].quaternion.clone().multiply(new THREE.Quaternion().fromArray(smallQuat(2)));
ch.bones[3].quaternion.copy(gq);
ch.commitTweak(3);
out.gizmo = { bone: 3, local: gq.toArray(), tweak: ch.tweaks.get(3).toArray() };
ch.applyPose();
out.gizmo.world = worlds(ch);

// bestTime (app.js, verbatim)
const _box = new THREE.Box3(), _v = new THREE.Vector3();
function bestTime(ch, clip, calmOnly = false) {
  const d = clip.duration;
  if (d < 0.1) { ch.time = 0; ch.applyPose(); return { time: 0, strain: ch.poseStress() }; }
  const frames = [];
  for (let i = 0; i <= 20; i++) {
    ch.time = d * (0.08 + (0.84 * i) / 20);
    ch.applyPose();
    const s = ch.poseBounds(_box).getSize(_v);
    frames.push({ time: ch.time, reach: s.x + s.y * 0.6 + s.z * 0.5, strain: ch.poseStress() });
  }
  const reaches = frames.map((f) => f.reach), strains = frames.map((f) => f.strain);
  const rMin = Math.min(...reaches), rMax = Math.max(...reaches), sMin = Math.min(...strains), sMax = Math.max(...strains);
  let best = frames[0], bestScore = -Infinity;
  for (const f of frames) {
    const score = calmOnly ? -f.strain : (f.reach - rMin) / (rMax - rMin + 1e-6) - 1.2 * (f.strain - sMin) / (sMax + 1e-6);
    if (score > bestScore) { bestScore = score; best = f; }
  }
  return best;
}
{
  const c = make(skl);
  c.setClip(clipA);
  out.best = { reach: bestTime(c, clipA), calm: bestTime(c, clipA, true), calmB: (c.setClip(clipB), bestTime(c, clipB, true)) };
}

// flat League rig: spine, neck, head and shoulders all hang off the root
{
  const flatJoints = joints.map((j) => ({ ...j }));
  const tmp = make(skl);
  for (const i of [2, 3, 4, 5, 6, 9]) {
    const p = new THREE.Vector3(), q = new THREE.Quaternion(), s = new THREE.Vector3();
    tmp.bones[i].matrixWorld.decompose(p, q, s);
    // back to file space: x mirrored, quaternion (x, -y, -z, w)
    flatJoints[i] = { ...joints[i], parent: 0, t: [-p.x, p.y, p.z], r: [q.x, -q.y, -q.z, q.w] };
  }
  const f = make({ joints: flatJoints, influences: joints.map((_, i) => i), legacy: false, driven: [] });
  Object.assign(f.adjust, adjust);
  f.poseFrom(clipA, 0.9);
  out.flat = { joints: flatJoints, flat: !!f.torso, members: f.torso ? f.torso.members.map((m) => [f.bones.indexOf(m.bone), m.share]) : [], world: worlds(f), landmarks: lm(f.landmarks()) };
}

// Deadlock-style: lit (cloth sway) and driven joints
{
  const driven = [
    { type: 'orient', bone: 20, targets: [{ bone: 5, weight: 1, q: smallQuat(3), v: [0, 0, 0] }], total: 1 },
    { type: 'point', bone: 21, targets: [{ bone: 8, weight: 1, q: [0, 0, 0, 1], v: [1, 2, 3] }, { bone: 11, weight: 0.5, q: [0, 0, 0, 1], v: [-2, 0, 1] }], total: 1.5 },
  ];
  const d = make({ ...skl, driven }, true);
  d.swayTime = 1.3;
  d.tweaks.set(20, tweakQ.clone());
  d.tweaks.set(2, tweakQ.clone());
  d.poseFrom(clipA, 0.4);
  out.deadlock = { driven, world: worlds(d), cloth: d.cloth.map((c) => [c.i, c.depth, c.phase]) };
}

// shots
{
  const R = Character.REF, k = Character.REF_HEADTOP;
  const from = [0, R.knee * k, R.pelvis * k, R.chest * k, R.chin * k, R.eyes * k, k];
  const to = [0.01, 0.30, 0.55, 0.66, 0.78, 0.88, 0.97];
  const map = (x) => {
    const slope = (to[to.length - 1] - to[0]) / (from[from.length - 1] - from[0]);
    if (x <= from[0]) return to[0] + (x - from[0]) * slope;
    if (x >= from[from.length - 1]) return to[to.length - 1] + (x - from[from.length - 1]) * slope;
    let i = 0; while (x > from[i + 1]) i++;
    return to[i] + (to[i + 1] - to[i]) * ((x - from[i]) / (from[i + 1] - from[i]));
  };
  const subjects = [
    { anchor: new THREE.Vector3(3, 0.5, -2), height: 180, bodyBottom: 0.1, map, metre: null },
    { anchor: new THREE.Vector3(0, 0, 0), height: 150, bodyBottom: 0, map: null, metre: 75 },
  ];
  const opts = [{ side: 10, zoom: 1.1, lift: 0.05, reveal: 0.5, aspect: 16 / 9, blur: 1 }, { side: 0, zoom: 1, lift: 0, reveal: 0, aspect: 9 / 16, blur: 2 }];
  const times = [0, 0.3, 1.2, 1.45, 2.5, 4, 5.85, 7];
  out.shots = { from, to, subjects: subjects.map((s) => ({ anchor: s.anchor.toArray(), height: s.height, bodyBottom: s.bodyBottom, map: !!s.map, metre: s.metre })), opts, cases: [] };
  for (const [name, shot] of Object.entries(SHOTS)) {
    subjects.forEach((s, si) => opts.forEach((o, oi) => times.forEach((t) => {
      const c = shotCamera(shot, t, s, o);
      out.shots.cases.push({ name, si, oi, t, position: c.position.toArray(), quaternion: c.quaternion.toArray(), target: c.target.toArray(), fov: c.fov, focus: c.focus, lens: c.lens, yaw: c.yaw });
    })));
  }
  out.hero = { framesTall: HERO.framesTall, aim: [0, 0.5, 1.3, 2.71, 5.5, 5.85].map((t) => [t, HERO.aim(t), HERO.speed(t), HERO.scale(t), HERO.pitch(t)]) };
}

// video.js animAt, verbatim (st / v given per case)
{
  const ease = (x) => x * x * (3 - 2 * x);
  function animAt(t, st, v) {
    const C = st.clip, d = C.duration;
    const idle = st.idle && st.idle.clip !== C ? st.idle.clip : null;
    const wrap = (x, len) => ((x % len) + len) % len;
    const first = v.animStart * d;
    const local = (Math.max(0, t) - v.animDelay) * v.speed;
    if (local < 0) return idle ? { a: idle, ta: wrap(Math.max(0, t) * v.speed, idle.duration) } : { a: C, ta: first };
    const tau = first + local;
    const lead = idle && v.animDelay > 0 ? Math.min(0.3, d * 0.2) : 0;
    if (local < lead) return { a: idle, ta: wrap(Math.max(0, t) * v.speed, idle.duration), b: C, tb: Math.min(tau, d), w: ease(local / lead) };
    if (v.animEnd === 'loop' || (v.animEnd === 'idle' && st.idle && st.idle.clip === C)) return { a: C, ta: wrap(tau, d) };
    if (v.animEnd === 'hold' || !idle) return { a: C, ta: Math.min(tau, d) };
    const fade = Math.min(0.4, d * 0.3), start = d - fade;
    if (tau <= start) return { a: C, ta: tau };
    const ti = wrap(tau - start, idle.duration);
    const w = ease(Math.min(1, (tau - start) / fade));
    return w >= 1 ? { a: idle, ta: ti } : { a: C, ta: Math.min(tau, d), b: idle, tb: ti, w };
  }
  const C = { duration: 2 }, I = { duration: 3.2 };
  const name = (c) => (c === C ? 'chosen' : 'idle');
  out.animAt = [];
  for (const idleMode of ['none', 'other', 'same'])
    for (const animEnd of ['idle', 'hold', 'loop'])
      for (const [animDelay, speed, animStart] of [[0, 1, 0], [0.5, 1.5, 0.25], [1, 0.75, 0]]) {
        const st = { clip: C, idle: idleMode === 'none' ? null : { clip: idleMode === 'same' ? C : I } };
        const v = { animDelay, speed, animStart, animEnd };
        for (const t of [0, 0.2, 0.55, 0.9, 1.4, 1.75, 2.1, 2.6, 3.3, 6]) {
          const k = animAt(t, st, v);
          out.animAt.push({ idleMode, v, t, a: name(k.a), ta: k.ta, b: k.b ? name(k.b) : null, tb: k.tb ?? null, w: k.w ?? null });
        }
      }
}

process.stdout.write(JSON.stringify(out));
