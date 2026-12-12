// A Deadlock hero, as Source 2 Viewer exports it (.glb: skinned mesh, skeleton, every animation clip), turned into
// the same three things a League skin gives the viewer: a mesh shaped like a parsed .skn, a skeleton like a parsed
// .skl and clips like a parsed .anm. The Character class then poses, frames and renders it like any League model.
//
// League data is left-handed and Character mirrors it on X; this data is right-handed, so it is mirrored here once
// and the two mirrors cancel. Everything Deadlock (heroes and maps) shares one scale, DEADLOCK_SCALE app units per
// metre, so heroes keep their real sizes next to each other and on a map; Venator (2.59 m) stands about as tall as
// the League models the camera moves were tuned on.
import * as THREE from 'three';
import { elfHash } from './skl.js';

export const DEADLOCK_SCALE = 75;
const COMPONENTS = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4, MAT4: 16 };
const ARRAYS = { 5120: Int8Array, 5121: Uint8Array, 5122: Int16Array, 5123: Uint16Array, 5125: Uint32Array, 5126: Float32Array };
const NORM = { 5120: 127, 5121: 255, 5122: 32767, 5123: 65535 };

function parseGlb(buffer) {
  const dv = new DataView(buffer);
  if (dv.getUint32(0, true) !== 0x46546c67) throw new Error('Not a .glb file');
  let o = 12, json = null, bin = null;
  while (o < buffer.byteLength) {
    const len = dv.getUint32(o, true), type = dv.getUint32(o + 4, true);
    if (type === 0x4e4f534a) json = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, o + 8, len)));
    else if (type === 0x004e4942) bin = new Uint8Array(buffer, o + 8, len);
    o += 8 + len;
  }
  return { json, bin };
}

/** Reads an accessor into a plain typed array (count * components), normalised integers turned to 0..1. */
function accessorReader(json, bin) {
  const cache = new Map();
  return (index, asFloat = false) => {
    const key = index + (asFloat ? 'f' : '');
    if (cache.has(key)) return cache.get(key);
    const a = json.accessors[index], view = json.bufferViews[a.bufferView];
    const Type = ARRAYS[a.componentType], comps = COMPONENTS[a.type], size = Type.BYTES_PER_ELEMENT;
    const stride = view.byteStride || comps * size, start = (view.byteOffset || 0) + (a.byteOffset || 0);
    const out = asFloat || (a.normalized && NORM[a.componentType]) ? new Float32Array(a.count * comps) : new Type(a.count * comps);
    const dv = new DataView(bin.buffer, bin.byteOffset);
    const get = { 5120: 'getInt8', 5121: 'getUint8', 5122: 'getInt16', 5123: 'getUint16', 5125: 'getUint32', 5126: 'getFloat32' }[a.componentType];
    const scale = a.normalized ? 1 / NORM[a.componentType] : 1;
    for (let i = 0; i < a.count; i++) {
      const base = start + i * stride;
      for (let c = 0; c < comps; c++) out[i * comps + c] = dv[get](base + c * size, true) * scale;
    }
    cache.set(key, out);
    return out;
  };
}

/** One keyframed channel sampled with linear interpolation (rotations: normalised lerp along the short way). */
function channelSampler(times, values, comps) {
  const last = times.length - 1;
  return (t, out) => {
    if (t <= times[0] || last === 0) { for (let c = 0; c < comps; c++) out[c] = values[c]; return; }
    if (t >= times[last]) { for (let c = 0; c < comps; c++) out[c] = values[last * comps + c]; return; }
    let lo = 0, hi = last;
    while (hi - lo > 1) { const mid = (lo + hi) >> 1; if (times[mid] <= t) lo = mid; else hi = mid; }
    const u = (t - times[lo]) / (times[hi] - times[lo] || 1), a = lo * comps, b = hi * comps;
    if (comps === 4) {
      const dot = values[a] * values[b] + values[a + 1] * values[b + 1] + values[a + 2] * values[b + 2] + values[a + 3] * values[b + 3];
      const sgn = dot < 0 ? -1 : 1;
      let len = 0;
      for (let c = 0; c < 4; c++) { out[c] = values[a + c] * (1 - u) + values[b + c] * u * sgn; len += out[c] * out[c]; }
      len = Math.sqrt(len) || 1;
      for (let c = 0; c < 4; c++) out[c] /= len;
    } else for (let c = 0; c < comps; c++) out[c] = values[a + c] * (1 - u) + values[b + c] * u;
  };
}

/** Source 2's hash of a bone name (MurmurHash2 of the lower-case name), which is how a model's constraints name bones. */
function boneHash(name) {
  const d = new TextEncoder().encode(name.toLowerCase()), m = 0x5bd1e995;
  let h = (0x31415926 ^ d.length) | 0, i = 0;
  for (; d.length - i >= 4; i += 4) {
    let k = Math.imul(d[i] | d[i + 1] << 8 | d[i + 2] << 16 | d[i + 3] << 24, m);
    k = Math.imul(k ^ (k >>> 24), m);
    h = Math.imul(h, m) ^ k;
  }
  const left = d.length - i;
  if (left > 2) h ^= d[i + 2] << 16;
  if (left > 1) h ^= d[i + 1] << 8;
  if (left > 0) h = Math.imul(h ^ d[i], m);
  h = Math.imul(h ^ (h >>> 13), m);
  return (h ^ (h >>> 15)) >>> 0;
}

/** A Source 2 material that multiplies its colour by the vertex colours (the decoder keeps its settings in extras). */
const usesVertexColor = (m) => m?.extras?.vmat?.IntParams?.F_VERTEX_COLOR === 1;

/**
 * @param meshVisible one flag per glTF mesh: whether the model shows it by default (optional)
 * @param constraints bones the game drives from other bones (deadlock.js boneConstraints; optional)
 * @returns {{ skn, skl, clips: [{ name, clip }], textures: Map<materialName, imageUri>, height, hiddenParts }}
 */
export function convertGlbHero(buffer, meshVisible = null, constraints = null) {
  const { json, bin } = parseGlb(buffer);
  const read = accessorReader(json, bin);
  const nodes = json.nodes || [];
  const parentOf = new Array(nodes.length).fill(-1);
  nodes.forEach((n, i) => (n.children || []).forEach((c) => { parentOf[c] = i; }));
  const localOf = (n) => {
    const m = new THREE.Matrix4();
    if (n.matrix) m.fromArray(n.matrix);
    else m.compose(new THREE.Vector3().fromArray(n.translation || [0, 0, 0]), new THREE.Quaternion().fromArray(n.rotation || [0, 0, 0, 1]), new THREE.Vector3().fromArray(n.scale || [1, 1, 1]));
    return m;
  };
  const worldOf = (i) => { const m = new THREE.Matrix4(); for (let k = i; k >= 0; k = parentOf[k]) m.premultiply(localOf(nodes[k])); return m; };

  // the body: every skinned mesh on the hero's skeleton (a hero can keep its head in a mesh of its own); the
  // separate "…_only" weapon variants are left out
  const skinned = nodes.map((n, i) => ({ n, i })).filter(({ n }) => n.mesh !== undefined && n.skin !== undefined);
  const main = skinned.filter(({ n }) => !/_only$/i.test(json.meshes[n.mesh].name || '')).sort((a, b) => json.meshes[b.n.mesh].primitives.length - json.meshes[a.n.mesh].primitives.length)[0] || skinned[0];
  if (!main) throw new Error('The decoded hero has no skinned mesh.');
  // alternates are left out too: menu faces ("head_ui_gritty") and variants named after another mesh
  // ("shoulder_armor_nocross" next to "shoulder_armor")
  const short = (n) => String(json.meshes[n.mesh].name || '').split('.').pop();
  const onSkin = skinned.filter(({ n }) => n.skin === main.n.skin && !/_only$/i.test(short(n)));
  const names = onSkin.map(({ n }) => short(n));
  const parts = onSkin.filter(({ n }) => !/(^|_)ui_/i.test(short(n)) && !names.some((o) => o !== short(n) && short(n).startsWith(o + '_')));
  const skin = json.skins[main.n.skin];
  const jointNodes = skin.joints;
  const jointOf = new Map(jointNodes.map((node, j) => [node, j]));

  // skeleton: local transforms; the first joints also take any non-joint parents above them (scene orientation)
  const joints = jointNodes.map((node, j) => {
    const n = nodes[node];
    let parent = -1, m = localOf(n);
    for (let p = parentOf[node]; p >= 0; p = parentOf[p]) {
      if (jointOf.has(p)) { parent = jointOf.get(p); break; }
      m.premultiply(localOf(nodes[p]));
    }
    const t = new THREE.Vector3(), r = new THREE.Quaternion(), s = new THREE.Vector3();
    m.decompose(t, r, s);
    return { name: n.name || 'joint' + j, parent, t: t.toArray(), r: r.toArray(), s: s.toArray(), hash: elfHash(n.name || 'joint' + j) };
  });

  // mesh: every part of the body, one after another
  const prims = parts.flatMap(({ n, i }) => json.meshes[n.mesh].primitives
    .filter((p) => p.attributes.POSITION !== undefined && p.indices !== undefined).map((p) => ({ p, node: i, world: worldOf(i), mesh: n === main.n ? '' : short(n), meshIndex: n.mesh })));
  // the model's own default look (deadlock.js reads it from the .vmdl): ability props such as Rat King's banner and
  // sewer lid, and the weapon's other ammo counts, start hidden like in the game; Model > Parts can still show them
  const shown = Array.isArray(meshVisible) && meshVisible.length === json.meshes.length ? meshVisible : null;
  const hiddenParts = [];
  // vertex colours, white where a part has none: some materials take their colour from them (Rat King's fur is a
  // blank texture times dark brown vertex colours); only made when such a part is there
  const usesColors = (p) => p.attributes.COLOR_0 !== undefined && usesVertexColor(json.materials?.[p.material]);
  const anyColors = prims.some(({ p }) => usesColors(p));
  // parts can share one vertex block: a mod model exported as one big mesh gives every material its own index list
  // into the same vertices (OSIC Elite Haze: 101 parts on one 476,617-vertex block). Each block is copied once and
  // its parts index into it; copied once per part it came to 48 million vertices, past what the graphics card takes,
  // and most of the body vanished
  const a = (p, name) => p.attributes[name] ?? '';
  const blockKey = ({ p, node }) => [node, a(p, 'POSITION'), a(p, 'NORMAL'), a(p, 'TEXCOORD_0'), a(p, 'JOINTS_0'), a(p, 'WEIGHTS_0'), usesColors(p) ? a(p, 'COLOR_0') : ''].join('|');
  let vertexCount = 0, indexCount = 0;
  const blockSize = new Map();
  for (const prim of prims) {
    const key = blockKey(prim);
    if (!blockSize.has(key)) { blockSize.set(key, json.accessors[prim.p.attributes.POSITION].count); vertexCount += blockSize.get(key); }
    indexCount += json.accessors[prim.p.indices].count;
  }
  const positions = new Float32Array(vertexCount * 3), normals = new Float32Array(vertexCount * 3), uvs = new Float32Array(vertexCount * 2);
  const boneIndices = new Uint16Array(vertexCount * 4), weights = new Float32Array(vertexCount * 4), indices = new Uint32Array(indexCount);
  const colors = anyColors ? new Uint16Array(vertexCount * 4).fill(65535) : null;
  const submeshes = [];
  const nm = new THREE.Matrix3(), v = new THREE.Vector3();
  let vo = 0, io = 0;
  const blockStart = new Map(); // block key -> where its vertices start
  const materialOf = new Map(); // part name -> material name (parts of other meshes are named "head: priest_hair")
  for (const prim of prims) {
    const { p, world: meshWorld, mesh, meshIndex } = prim;
    const idx = read(p.indices);
    // the vertices this part uses: a part of a shared block covers only its own stretch of it (which bones move it)
    let lo = Infinity, hi = -1;
    for (let k = 0; k < idx.length; k++) { const x = idx[k]; if (x < lo) lo = x; if (x > hi) hi = x; }
    if (hi < 0) lo = hi = 0;
    const key = blockKey(prim);
    if (blockStart.has(key)) {
      addPart(prim, idx, blockStart.get(key), lo, hi);
      continue;
    }
    blockStart.set(key, vo);
    nm.getNormalMatrix(meshWorld);
    const pos = read(p.attributes.POSITION, true), count = pos.length / 3;
    const nor = p.attributes.NORMAL !== undefined ? read(p.attributes.NORMAL, true) : null;
    const uv = p.attributes.TEXCOORD_0 !== undefined ? read(p.attributes.TEXCOORD_0, true) : null;
    const jn = p.attributes.JOINTS_0 !== undefined ? read(p.attributes.JOINTS_0) : null;
    const wt = p.attributes.WEIGHTS_0 !== undefined ? read(p.attributes.WEIGHTS_0, true) : null;
    const vc = colors && usesColors(p) ? read(p.attributes.COLOR_0, true) : null;
    for (let i = 0; i < count; i++) {
      v.fromArray(pos, i * 3).applyMatrix4(meshWorld).toArray(positions, (vo + i) * 3);
      if (nor) v.fromArray(nor, i * 3).applyMatrix3(nm).normalize().toArray(normals, (vo + i) * 3);
      if (uv) { uvs[(vo + i) * 2] = uv[i * 2]; uvs[(vo + i) * 2 + 1] = uv[i * 2 + 1]; }
      for (let k = 0; k < 4; k++) { boneIndices[(vo + i) * 4 + k] = jn ? jn[i * 4 + k] : 0; weights[(vo + i) * 4 + k] = wt ? wt[i * 4 + k] : (k === 0 ? 1 : 0); }
    }
    if (vc) {
      const n = json.accessors[p.attributes.COLOR_0].type === 'VEC3' ? 3 : 4;
      // Source 2 paints them in sRGB (Rat King's fur averages a quarter brightness: dark grey-brown); the shader wants linear
      const lin = (c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
      for (let i = 0; i < count; i++) for (let k = 0; k < 3; k++) colors[(vo + i) * 4 + k] = Math.round(lin(Math.min(1, Math.max(0, vc[i * n + k]))) * 65535);
    }
    addPart(prim, idx, vo, lo, hi);
    vo += count;
  }
  function addPart({ p, mesh, meshIndex }, idx, base, lo, hi) {
    // winding reversed: Character flips it back when it mirrors the mesh
    for (let k = 0; k + 2 < idx.length; k += 3) { indices[io + k] = idx[k] + base; indices[io + k + 1] = idx[k + 2] + base; indices[io + k + 2] = idx[k + 1] + base; }
    const mat = p.material !== undefined ? json.materials[p.material] : null;
    const matName = (mat && mat.name) || 'part' + submeshes.length;
    let name = mesh ? `${mesh}: ${matName}` : matName;
    for (let k2 = 2; submeshes.some((x) => x.name === name); k2++) name = (mesh ? `${mesh}: ${matName}` : matName) + ' ' + k2;
    materialOf.set(name, matName);
    if (shown && !shown[meshIndex]) hiddenParts.push(name);
    submeshes.push({ name, startVertex: base + lo, vertexCount: hi - lo + 1, startIndex: io, indexCount: idx.length });
    io += idx.length;
  }

  const k = DEADLOCK_SCALE;
  // mirror on X (see the top), scale
  for (let i = 0; i < vertexCount; i++) { positions[i * 3] *= -k; positions[i * 3 + 1] *= k; positions[i * 3 + 2] *= k; normals[i * 3] = -normals[i * 3]; }
  for (const j of joints) { j.t = [-j.t[0] * k, j.t[1] * k, j.t[2] * k]; j.r = [j.r[0], -j.r[1], -j.r[2], j.r[3]]; }

  // textures: each material's colour, normal and ORM (occlusion / roughness / metalness) images, PNGs next to the .glb
  const image = (t) => {
    const src = t && t.index !== undefined ? json.textures[t.index]?.source : undefined;
    const uri = src !== undefined ? json.images[src]?.uri : null;
    return uri ? decodeURIComponent(uri) : null;
  };
  const textures = new Map(), maps = new Map();
  for (const m of json.materials || []) {
    const base = image(m.pbrMetallicRoughness?.baseColorTexture);
    if (base) textures.set(m.name, base);
    // doubleSided: thin parts (hair cards, cloth) are drawn from both sides in the game; alphaCutoff: where cut-outs cut
    maps.set(m.name, { normal: image(m.normalTexture), orm: image(m.pbrMetallicRoughness?.metallicRoughnessTexture) || image(m.occlusionTexture), doubleSided: !!m.doubleSided, cutoff: m.alphaMode === 'MASK' ? (m.alphaCutoff ?? 0.5) : null, vertexColor: usesVertexColor(m) && !!colors });
  }

  // clips: one per glTF animation, its tracks matched to joints by name hash like League's
  const clips = (json.animations || []).map((anim) => {
    const byJoint = new Map();
    let duration = 0;
    for (const ch of anim.channels) {
      const j = jointOf.get(ch.target.node);
      if (j === undefined) continue;
      const smp = anim.samplers[ch.sampler], times = read(smp.input, true), values = read(smp.output, true);
      duration = Math.max(duration, times[times.length - 1] || 0);
      const comps = ch.target.path === 'rotation' ? 4 : 3;
      if (!byJoint.has(j)) byJoint.set(j, {});
      byJoint.get(j)[ch.target.path] = channelSampler(times, values, comps);
    }
    const tracks = [...byJoint], hashes = new Uint32Array(tracks.map(([j]) => joints[j].hash));
    const tmp = [0, 0, 0, 0];
    const clip = {
      kind: 'gltf', duration, fps: 30, hashes,
      sample(track, time, T, R, S) {
        const c = tracks[track][1];
        let mask = 0;
        if (c.translation) { c.translation(time, tmp); T[0] = -tmp[0] * k; T[1] = tmp[1] * k; T[2] = tmp[2] * k; mask |= 1; }
        if (c.rotation) { c.rotation(time, tmp); R[0] = tmp[0]; R[1] = -tmp[1]; R[2] = -tmp[2]; R[3] = tmp[3]; mask |= 2; }
        if (c.scale) { c.scale(time, tmp); S[0] = tmp[0]; S[1] = tmp[1]; S[2] = tmp[2]; mask |= 4; }
        return mask;
      },
    };
    const name = String(anim.name || 'clip').split('/').pop();
    return { name, clip };
  }).filter((c) => c.clip.duration > 0 || c.clip.hashes.length);

  // constraints, as joint indices: only those whose bones are all here and whose bone no clip animates by itself
  const driven = [];
  if (constraints?.length) {
    const byHash = new Map(joints.map((j, i) => [boneHash(j.name), i])), byName = new Map(joints.map((j, i) => [j.name.toLowerCase(), i]));
    const find = (b) => byName.get((b.name || '').toLowerCase()) ?? byHash.get(b.bone);
    const animated = new Set();
    for (const anim of json.animations || []) for (const ch of anim.channels) {
      const j = jointOf.get(ch.target.node);
      if (j === undefined || ch.target.path !== 'rotation' || animated.has(j)) continue;
      const o = json.accessors[anim.samplers[ch.sampler].output];
      if (o.count < 2) continue;
      const v = read(anim.samplers[ch.sampler].output, true);
      for (let i = 4; i < v.length; i++) if (Math.abs(v[i] - v[i % 4]) > 2e-3) { animated.add(j); break; }
    }
    const depth = (i) => { let n = 0; for (let p = joints[i].parent; p >= 0 && n < 999; p = joints[p].parent) n++; return n; };
    for (const c of constraints) {
      const bone = find(c), targets = c.targets.map((t) => ({ bone: find(t), weight: t.weight, q: t.q, v: t.v.map((x) => x * 0.0254 * k) }));
      if (bone === undefined || animated.has(bone) || targets.some((t) => t.bone === undefined || t.bone === bone)) continue;
      const total = targets.reduce((n, t) => n + t.weight, 0);
      if (c.type === 'orient' ? targets.length !== 1 : Math.abs(total) < 1e-3) continue;
      driven.push({ type: c.type, bone, targets, total, depth: depth(bone) });
    }
    driven.sort((a, b) => a.depth - b.depth); // parents first
  }

  return { skn: { vertexCount, positions, normals, uvs, indices, boneIndices, weights, submeshes, colors }, skl: { joints, influences: [], legacy: false, driven }, clips, textures, maps, materialOf, scale: k, hiddenParts };
}
