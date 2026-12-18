// Reference numbers for tests/real_skin.rs: rebuilds the dumped model with the 1.2.7 Character (see that file).
import * as THREE from 'three';
import { readFileSync } from 'node:fs';
import { Character } from './src/character.js';
console.info = () => {};
const m = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const n = m.positions.length / 3;
const skn = { vertexCount: n, positions: new Float32Array(m.positions), normals: new Float32Array(m.normals), uvs: new Float32Array(n * 2), indices: new Uint32Array(m.indices), submeshes: m.submeshes, boneIndices: new Uint16Array(m.boneIndices), weights: new Float32Array(m.weights) };
const skl = { joints: m.joints, influences: m.joints.map((_, i) => i), legacy: false, driven: [] };
const ch = new Character({ skn, skl, textureFor: () => null, hidden: m.submeshes.filter((s) => !s.visible).map((s) => s.name) });
const out = { head: ch.bones.indexOf(ch.headBone), flat: !!ch.torso, cases: [] };
for (const a of m.adjusts) {
  Object.assign(ch.adjust, a);
  ch.poseFrom(null, 0);
  const L = ch.landmarks(), b = ch.poseBounds();
  ch.refine(1);
  out.cases.push({ world: ch.bones.map((x) => x.matrixWorld.elements.slice()), landmarks: L, bounds: [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z], stress: ch.poseStress(), refined: [...ch.finePos.array] });
}
process.stdout.write(JSON.stringify(out));
