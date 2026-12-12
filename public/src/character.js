// Builds a posable three.js character from League mesh / skeleton / texture data.
import * as THREE from 'three';
import { SkinFix } from './skinfix.js';
import { freeOnUpload } from './texmem.js';

/** Uniforms shared by every character material, so the look updates everywhere at once. */
const _mix = new THREE.Quaternion();
const _euler = new THREE.Euler();

export const lookUniforms = {
  uRelight: { value: 0.5 },
  uTexGain: { value: 1 },
  uRimColorA: { value: new THREE.Color(0, 0, 0) },
  uRimDirA: { value: new THREE.Vector3(-1, 0.3, -0.4).normalize() },
  uRimPowerA: { value: 3 },
  uRimColorB: { value: new THREE.Color(0, 0, 0) },
  uRimDirB: { value: new THREE.Vector3(1, 0.3, -0.4).normalize() },
  uRimPowerB: { value: 3 },
};

/**
 * League textures are hand painted with the lighting baked in, so a plain PBR material
 * double-shades them. This material blends the painted texture with real lighting
 * (uRelight) and adds two view-space rim lights for the cinematic edge glow.
 */
function makePaintedMaterial(texture) {
  const m = new THREE.MeshStandardMaterial({ map: texture || null, color: texture ? 0xffffff : 0x8a8794, roughness: 0.7, metalness: 0 });
  // 1 for materials with real normal / roughness maps (Deadlock heroes): they are always fully lit
  m.userData.pbr = { value: 0 };
  m.userData.rim = { value: 1 }; // how much of the look's edge light this material takes
  m.onBeforeCompile = (shader) => {
    Object.assign(shader.uniforms, lookUniforms);
    shader.uniforms.uPbr = m.userData.pbr;
    shader.uniforms.uRimScale = m.userData.rim;
    shader.fragmentShader = shader.fragmentShader
      .replace('#include <common>', `#include <common>
uniform float uRelight;
uniform float uPbr;
uniform float uRimScale;
uniform float uTexGain;
uniform vec3 uRimColorA; uniform vec3 uRimDirA; uniform float uRimPowerA;
uniform vec3 uRimColorB; uniform vec3 uRimDirB; uniform float uRimPowerB;`)
      .replace('#include <opaque_fragment>', `{
  vec3 cineN = normalize( normal );
  vec3 cineV = normalize( vViewPosition );
  outgoingLight = mix( diffuseColor.rgb * uTexGain, outgoingLight, max( uRelight, uPbr ) );
  float cineEdge = 1.0 - saturate( dot( cineN, cineV ) );
  outgoingLight += uRimScale * uRimColorA * pow( cineEdge, uRimPowerA ) * smoothstep( -0.25, 0.75, dot( cineN, uRimDirA ) );
  outgoingLight += uRimScale * uRimColorB * pow( cineEdge, uRimPowerB ) * smoothstep( -0.25, 0.75, dot( cineN, uRimDirB ) );
}
#include <opaque_fragment>`);
  };
  m.customProgramCacheKey = () => 'skinshot-painted-2';
  return m;
}

/** reload: reads the pixels again (texmem.parkHidden lets a hidden part's texture go until it is shown). */
export function makeTexture(decoded, maxAnisotropy = 8, reload = null) {
  const tex = new THREE.DataTexture(decoded.data, decoded.width, decoded.height, THREE.RGBAFormat, THREE.UnsignedByteType);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
  tex.magFilter = THREE.LinearFilter;
  tex.minFilter = THREE.LinearMipmapLinearFilter;
  tex.generateMipmaps = true;
  tex.anisotropy = maxAnisotropy;
  tex.flipY = false;
  tex.userData.hasAlpha = decoded.hasAlpha;
  tex.userData.reload = reload;
  tex.needsUpdate = true;
  // the decoded pixels (4096 px skins: 64 MB each) leave RAM once the GPU has them: ~300 MB for a full skin
  freeOnUpload(tex);
  return tex;
}

const T = [0, 0, 0], R = [0, 0, 0, 1], S = [1, 1, 1];
const _m = new THREE.Matrix4(), _v = new THREE.Vector3(), _q = new THREE.Quaternion();
const _wq = new THREE.Quaternion(), _t = new THREE.Quaternion(), _d = new THREE.Vector3(), _axis = new THREE.Vector3();
const _up = new THREE.Vector3(0, 1, 0), _fwd = new THREE.Vector3(0, 0, 1);
const _b1 = new THREE.Vector3(), _b2 = new THREE.Vector3(), _b3 = new THREE.Vector3(), _m2 = new THREE.Matrix4(), _m3 = new THREE.Matrix4();

/**
 * Makes every part's normals usable for lighting, whatever tool exported the skin. Some custom skins ship normals
 * that point into the body (the Maka Albarn Kayn: 96-100% of them against their triangles) or are missing. The game
 * barely lights with them, but here a part lit from the inside goes dark while rim and edge light, which ignore the
 * texture's colour, wash it out to white. Per part:
 *   - most normals face away from their triangles: they are turned around;
 *   - many are missing or broken (zero, not a number): they are rebuilt from the triangles.
 * Parts whose normals already agree (nearly all skins) are left exactly as they are. pos/nor/idx are already in this
 * app's axes. Returns what was repaired, per part name.
 */
function repairNormals(pos, nor, idx, submeshes) {
  const out = [];
  const parts = submeshes?.length ? submeshes : [{ name: 'mesh', startIndex: 0, indexCount: idx.length }];
  for (const sm of parts) {
    const s = sm.startIndex | 0, e = Math.min(idx.length, s + (sm.indexCount | 0));
    const verts = new Set();
    let agree = 0, against = 0;
    for (let k = s; k + 2 < e; k += 3) {
      const a = idx[k] * 3, b = idx[k + 1] * 3, c = idx[k + 2] * 3;
      const ux = pos[b] - pos[a], uy = pos[b + 1] - pos[a + 1], uz = pos[b + 2] - pos[a + 2];
      const vx = pos[c] - pos[a], vy = pos[c + 1] - pos[a + 1], vz = pos[c + 2] - pos[a + 2];
      const fx = uy * vz - uz * vy, fy = uz * vx - ux * vz, fz = ux * vy - uy * vx;
      for (const v of [a, b, c]) {
        verts.add(v);
        const d = nor[v] * fx + nor[v + 1] * fy + nor[v + 2] * fz;
        if (d > 0) agree++; else if (d < 0) against++;
      }
    }
    if (!verts.size) continue;
    let broken = 0;
    for (const v of verts) { const l = Math.hypot(nor[v], nor[v + 1], nor[v + 2]); if (!(l > 0.01) || !Number.isFinite(l)) broken++; }
    if (broken > verts.size * 0.2) {
      // rebuilt: each vertex gets the area-weighted direction of the triangles around it
      for (const v of verts) nor[v] = nor[v + 1] = nor[v + 2] = 0;
      for (let k = s; k + 2 < e; k += 3) {
        const a = idx[k] * 3, b = idx[k + 1] * 3, c = idx[k + 2] * 3;
        const ux = pos[b] - pos[a], uy = pos[b + 1] - pos[a + 1], uz = pos[b + 2] - pos[a + 2];
        const vx = pos[c] - pos[a], vy = pos[c + 1] - pos[a + 1], vz = pos[c + 2] - pos[a + 2];
        const fx = uy * vz - uz * vy, fy = uz * vx - ux * vz, fz = ux * vy - uy * vx;
        for (const v of [a, b, c]) { nor[v] += fx; nor[v + 1] += fy; nor[v + 2] += fz; }
      }
      for (const v of verts) { const l = Math.hypot(nor[v], nor[v + 1], nor[v + 2]) || 1; nor[v] /= l; nor[v + 1] /= l; nor[v + 2] /= l; }
      out.push(sm.name + ': rebuilt');
    } else if (against > agree * 1.5) {
      for (const v of verts) { nor[v] = -nor[v]; nor[v + 1] = -nor[v + 1]; nor[v + 2] = -nor[v + 2]; }
      out.push(sm.name + ': turned around');
    }
  }
  if (out.length) console.info('normals repaired:', out.join(', '));
  return out;
}

export class Character {
  /**
   * The reference body every framing and camera move is designed on: where each landmark sits, in heights from
   * the feet (0) to the top of the head (1). Measured on Pool Party Briar, the skin the video moves were tuned on,
   * so she frames exactly as before and every other skin is mapped onto her proportions.
   */
  static REF = { knee: 0.332, pelvis: 0.616, chest: 0.716, chin: 0.798, eyes: 0.899 };
  /** Briar's head top as a share of the height her video moves were tuned on (her ground-to-top): 193 / 203. */
  static REF_HEADTOP = 0.951;

  /**
   * @param skn parsed mesh, @param skl parsed skeleton or null
   * @param textureFor (submeshName) => THREE.Texture | null
   * @param hidden names of submeshes that start hidden
   * @param mapsFor (submeshName) => { normalMap, ormMap } | null: real surface maps (Deadlock), ORM as in glTF
   *   (R occlusion, G roughness, B metalness)
   * @param lit true for games that light every model for real (Deadlock): no painted-lighting blend at all
   */
  constructor({ skn, skl, textureFor, hidden = [], mapsFor = null, lit = false }) {
    this.root = new THREE.Group();
    this.root.name = 'character';
    this.clip = null;
    this.time = 0;
    // Deadlock heroes: their coats, tails and hair are moved by the game's cloth physics, not by the animation.
    // swayTime (seconds, set by video mode) gives them that gentle movement; null keeps the pose exactly as animated.
    this.clothSway = lit;
    this.swayTime = null;
    this.tweaks = new Map(); // bone index -> THREE.Quaternion applied on top of the animation
    this.animRotation = [];  // bone index -> rotation the animation alone gives (tweaked bones only)
    this.bones = [];
    this.boneByHash = new Map();
    this.bind = [];
    this.deformBones = new Set();

    const n = skn.vertexCount;
    // League is left-handed: mirror X and flip the triangle winding to get a right-handed mesh.
    const pos = new Float32Array(skn.positions), nor = new Float32Array(skn.normals);
    for (let i = 0; i < n; i++) { pos[i * 3] = -pos[i * 3]; nor[i * 3] = -nor[i * 3]; }
    const idx = n > 65535 ? new Uint32Array(skn.indices) : new Uint16Array(skn.indices); // Deadlock heroes can pass 65k vertices
    for (let i = 0; i + 2 < idx.length; i += 3) { const t = idx[i + 1]; idx[i + 1] = idx[i + 2]; idx[i + 2] = t; }
    this.normalRepairs = repairNormals(pos, nor, idx, skn.submeshes);

    const geo = new THREE.BufferGeometry();
    geo.setAttribute('position', new THREE.BufferAttribute(pos, 3));
    geo.setAttribute('normal', new THREE.BufferAttribute(nor, 3));
    geo.setAttribute('uv', new THREE.BufferAttribute(skn.uvs, 2));
    if (skn.colors) geo.setAttribute('color', new THREE.BufferAttribute(skn.colors, 4, true));
    geo.setIndex(new THREE.BufferAttribute(idx, 1));
    geo.computeBoundingBox();
    this.bindBox = geo.boundingBox.clone();
    this.height = Math.max(1e-3, this.bindBox.max.y - Math.min(0, this.bindBox.min.y));
    this.radius = this.bindBox.getSize(_v).length() / 2;

    const hiddenSet = new Set(hidden.map((h) => h.toLowerCase()));
    this.parts = skn.submeshes.map((sm, i) => {
      geo.addGroup(sm.startIndex, sm.indexCount, i);
      const texture = textureFor(sm.name);
      const material = makePaintedMaterial(texture);
      const maps = mapsFor ? mapsFor(sm.name) : null;
      // a real normal map marks a proper PBR material; without one (ported League skins with painted lighting,
      // the decoder's 1x1 placeholder) the material stays painted
      if (maps && (maps.normalMap || (lit && maps.ormMap))) {
        if (maps.normalMap) material.normalMap = maps.normalMap;
        if (maps.ormMap) { material.roughnessMap = material.metalnessMap = material.aoMap = maps.ormMap; material.roughness = material.metalness = 1; }
        material.userData.pbr.value = 1;
      }
      if (lit) {
        // Deadlock heroes are shaded as plain PBR (their own colour, roughness and reflections, no painted-light
        // blend), with only a trace of the look's edge light: that is how they look right
        material.userData.pbr.value = 1;
        material.userData.rim.value = 0.15;
        // the brightness a filmic tone curve gives them (three's ACES lifts the mid-tones by 1 / 0.6)
        material.color.setScalar(1.65);
      }
      if (maps?.vertexColor && skn.colors) material.vertexColors = true;
      material.visible = !hiddenSet.has(sm.name.toLowerCase());
      const twoSided = !!maps?.doubleSided;
      const part = { name: sm.name, material, texture, alpha: 'opaque', defaultVisible: material.visible, twoSided };
      if (twoSided) material.side = THREE.DoubleSide;
      if (texture && texture.userData.hasAlpha) this.setPartAlpha(part, 'cutout');
      if (maps?.cutoff != null && part.alpha === 'cutout') material.alphaTest = maps.cutoff;
      return part;
    });
    // Skins often carry the meshes of their recall and spell effects (particles, warps, clouds, a whole town).
    // The game only shows them during those animations, so they start hidden here; Model > Parts can show them.
    // Deadlock heroes are left out: their model file says what shows (glbhero's hiddenParts), and their part names
    // are material names a mod author picks. The OSIC Elite Haze skin's whole bodysuit is "smoke_update_baked_00",
    // and hiding it by name left her torso and legs out.
    const EFFECT = /recall|particle|vfx|(^|_)fx|warp|rift|flash|mist|cloud|smoke|trail|spark|portal/i;
    for (const p of this.parts) p.isEffect = !lit && EFFECT.test(p.name);
    if (this.parts.some((p) => !p.isEffect && p.material.visible)) {
      for (const p of this.parts) if (p.isEffect) { p.material.visible = false; p.defaultVisible = false; }
    }
    // The character's size comes from the visible body parts only, so far-off effect meshes can't inflate it
    // (it sets how strong the background blur is and how the previews are framed).
    {
      const body = new THREE.Box3();
      skn.submeshes.forEach((sm, i) => {
        if (!this.parts[i].material.visible) return;
        for (let k = sm.startIndex; k < sm.startIndex + sm.indexCount; k++) body.expandByPoint(_v.fromArray(pos, idx[k] * 3));
      });
      if (!body.isEmpty()) {
        this.bodyBox = body;
        this.height = Math.max(1e-3, body.max.y - Math.min(0, body.min.y));
        this.radius = body.getSize(_v).length() / 2;
      }
    }
    const materials = this.parts.map((p) => p.material);

    if (skl && skl.joints.length) {
      const joints = skl.joints;
      this.bones = joints.map((j) => { const b = new THREE.Bone(); b.name = j.name; return b; });
      if (skl.legacy) {
        // legacy skeletons store model-space matrices: mirror them, then derive local transforms
        const globals = joints.map((j) => {
          const g = j.global;
          return new THREE.Matrix4().set(
            g[0], -g[1], -g[2], -g[3],
            -g[4], g[5], g[6], g[7],
            -g[8], g[9], g[10], g[11],
            0, 0, 0, 1);
        });
        joints.forEach((j, i) => {
          const local = j.parent >= 0 && globals[j.parent] ? _m.copy(globals[j.parent]).invert().multiply(globals[i]) : _m.copy(globals[i]);
          local.decompose(this.bones[i].position, this.bones[i].quaternion, this.bones[i].scale);
        });
      } else {
        joints.forEach((j, i) => {
          const b = this.bones[i];
          b.position.set(-j.t[0], j.t[1], j.t[2]);
          b.quaternion.set(j.r[0], -j.r[1], -j.r[2], j.r[3]);
          b.scale.set(j.s[0], j.s[1], j.s[2]);
        });
      }
      joints.forEach((j, i) => {
        const parent = j.parent >= 0 && j.parent < this.bones.length && j.parent !== i ? this.bones[j.parent] : this.root;
        parent.add(this.bones[i]);
        this.boneByHash.set(j.hash >>> 0, i);
        this.bind.push({ p: this.bones[i].position.clone(), q: this.bones[i].quaternion.clone(), s: this.bones[i].scale.clone() });
      });

      this.driven = skl.driven || [];
      this.drivenBones = new Set(this.driven.map((d) => d.bone));

      const inf = skl.influences;
      const skinIndex = new Uint16Array(n * 4);
      for (let i = 0; i < n * 4; i++) {
        const b = skn.boneIndices[i];
        const joint = b < inf.length ? inf[b] : b;
        skinIndex[i] = joint < this.bones.length ? joint : 0;
        if (skn.weights[i] > 0) this.deformBones.add(skinIndex[i]);
      }
      // which joints move each part: hidden parts (alternate forms) must not clutter posing or framing
      skn.submeshes.forEach((sm, p) => {
        const set = this.parts[p].bones = new Set();
        const end = Math.min(n, sm.startVertex + sm.vertexCount) * 4;
        for (let i = sm.startVertex * 4; i < end; i++) if (skn.weights[i] > 0) set.add(skinIndex[i]);
      });
      geo.setAttribute('skinIndex', new THREE.BufferAttribute(skinIndex, 4));
      geo.setAttribute('skinWeight', new THREE.BufferAttribute(new Float32Array(skn.weights), 4));

      this.root.updateMatrixWorld(true);
      this.mesh = new THREE.SkinnedMesh(geo, materials);
      this.root.add(this.mesh);
      this.mesh.updateMatrixWorld(true);
      this.skeleton = new THREE.Skeleton(this.bones);
      this.mesh.bind(this.skeleton, this.mesh.matrixWorld);

      // A second, unskinned copy of the mesh shows the cleaned-up deformation (see skinfix.js).
      const fineGeo = new THREE.BufferGeometry();
      this.finePos = new THREE.BufferAttribute(new Float32Array(pos), 3);
      this.fineNor = new THREE.BufferAttribute(new Float32Array(nor), 3);
      fineGeo.setAttribute('position', this.finePos);
      fineGeo.setAttribute('normal', this.fineNor);
      fineGeo.setAttribute('uv', geo.getAttribute('uv'));
      if (geo.getAttribute('color')) fineGeo.setAttribute('color', geo.getAttribute('color'));
      fineGeo.setIndex(geo.index);
      for (const g of geo.groups) fineGeo.addGroup(g.start, g.count, g.materialIndex);
      this.fineMesh = new THREE.Mesh(fineGeo, materials);
      this.fineMesh.visible = false;
      this.fineMesh.frustumCulled = false;
      this.fineMesh.castShadow = true;
      this.fineMesh.receiveShadow = true;
      this.root.add(this.fineMesh);
      this.fix = new SkinFix({ positions: pos, normals: nor, indices: idx, skinIndex, skinWeight: geo.getAttribute('skinWeight').array });
      this.fixDirty = true;
      this.boneMats = new Float32Array(this.bones.length * 16);

      // How much skin every pair of joints shares: bending such a pair apart is what strains the surface.
      const share = new Map();
      for (let v = 0; v < n; v++) {
        for (let a = 0; a < 4; a++) {
          const wa = skn.weights[v * 4 + a];
          if (wa <= 0.02) continue;
          for (let b = a + 1; b < 4; b++) {
            const wb = skn.weights[v * 4 + b], ja = skinIndex[v * 4 + a], jb = skinIndex[v * 4 + b];
            if (wb <= 0.02 || ja === jb) continue;
            const key = ja < jb ? ja * 4096 + jb : jb * 4096 + ja;
            share.set(key, (share.get(key) || 0) + wa * wb);
          }
        }
      }
      this.pairs = [...share].sort((x, y) => y[1] - x[1]).slice(0, 300).map(([key, c]) => [Math.floor(key / 4096), key % 4096, c]);
      this.pairJoints = [...new Set(this.pairs.flatMap(([a, b]) => [a, b]))];
      this.pairQuat = this.bones.map(() => new THREE.Quaternion());
    } else {
      this.mesh = new THREE.Mesh(geo, materials);
      this.root.add(this.mesh);
    }
    this.mesh.frustumCulled = false;
    this.mesh.castShadow = true;
    this.mesh.receiveShadow = true;

    const find = (re) => this.bones.find((b) => re.test(b.name) && !/buffbone/i.test(b.name)) || null;
    this.headBone = find(/^(c_)?head$/i) || find(/head/i);
    this.chestBone = find(/^(c_)?(spine|chest)\d?$/i) || find(/spine|chest/i);
    this.pelvisBone = find(/pelvis|hip/i);
    this.neckBone = find(/neck/i);
    this.spineBones = this.bones.filter((b) => /spine|chest/i.test(b.name) && !/buffbone/i.test(b.name)).slice(0, 3);

    // Quick pose adjustments (radians). Each adjustable joint remembers which of its own
    // axes point up / sideways / forward in the bind pose, where the character faces +Z.
    this.adjust = Character.restAdjust();
    this.torso = this.findFlatTorso();
    // arm joints, found by their usual names (left = the character's own left): League puts the side first
    // ("L_Shoulder"), Deadlock last ("arm_upper_L"); Deadlock's helper, twist and IK joints are left out
    const sideBone = (side, re) => this.bones.find((b) => side.test(b.name) && re.test(b.name) && !/buffbone|twist|snap|clav|helper|ik|target|attach|weapon/i.test(b.name)) || null;
    this.arms = {};
    for (const [side, re] of [['L', /^(l|left)[_ ]|_l$/i], ['R', /^(r|right)[_ ]|_r$/i]]) {
      const shoulder = sideBone(re, /shoulder|upperarm|uparm|arm_upper/i);
      const elbow = sideBone(re, /elbow|forearm|lowerarm|arm_lower/i);
      const hand = elbow ? elbow.children.find((c) => c.isBone && /hand|wrist/i.test(c.name)) || elbow.children.find((c) => c.isBone) || null : null;
      this.arms[side] = { shoulder, elbow, hand };
    }
    this.axes = new Map();
    const inv = new THREE.Quaternion();
    for (const b of [this.headBone, this.neckBone, ...this.spineBones]) {
      if (!b || this.axes.has(b)) continue;
      b.getWorldQuaternion(inv).invert();
      this.axes.set(b, {
        up: new THREE.Vector3(0, 1, 0).applyQuaternion(inv).normalize(),
        right: new THREE.Vector3(1, 0, 0).applyQuaternion(inv).normalize(),
        fwd: new THREE.Vector3(0, 0, 1).applyQuaternion(inv).normalize(),
      });
    }
  }

  /**
   * Many League rigs do not chain the torso: spine, chest, neck and shoulders all hang directly
   * off the root, each animated on its own. Bending "the spine" there moves nothing else, so for
   * such rigs the body controls turn the whole upper body about the base of the spine instead.
   * Returns null for ordinary chained rigs.
   */
  findFlatTorso() {
    const base = this.spineBones[0];
    if (!base || !this.headBone) return null;
    for (let p = this.headBone; p; p = p.parent) if (p === base) return null; // chained: the head follows the spine
    const height = (b) => _v.setFromMatrixPosition(b.matrixWorld).y;
    const low = height(base), high = Math.max(...this.spineBones.map(height));
    const members = [];
    for (const bone of this.bones) {
      const topLevel = bone.parent === this.root || bone.parent === base.parent;
      if (!topLevel || bone === base.parent) continue;
      if (/snap|ground|world|layout|healthbar|overhead|center_loc|channel/i.test(bone.name)) continue;
      const y = height(bone);
      if (y < low - 1e-3) continue;
      members.push({ bone, share: high > low ? Math.min(1, Math.max(0, (y - low) / (high - low))) : 1 }); // higher joints turn further
    }
    return { base, members };
  }

  /** Twist / lean / side-bend of a flat rig: turn each upper-body joint about the base of the spine. */
  bendTorso(twist, lean, side) {
    if (!twist && !lean && !side) return;
    const { base, members } = this.torso, ax = this.axes.get(base);
    this.root.updateMatrixWorld(true);
    base.getWorldQuaternion(_wq);
    const up = _b1.copy(ax.up).applyQuaternion(_wq), right = _b2.copy(ax.right).applyQuaternion(_wq), fwd = _b3.copy(ax.fwd).applyQuaternion(_wq);
    const pivot = _d.setFromMatrixPosition(base.matrixWorld);
    for (const { bone, share } of members) {
      if (share <= 0) continue;
      _q.setFromAxisAngle(up, twist * share).multiply(_t.setFromAxisAngle(right, lean * share)).multiply(_t.setFromAxisAngle(fwd, side * share));
      _m.makeTranslation(pivot.x, pivot.y, pivot.z).multiply(_m2.makeRotationFromQuaternion(_q)).multiply(_m3.makeTranslation(-pivot.x, -pivot.y, -pivot.z));
      _m.multiply(bone.matrixWorld); // the joint's new place in the world
      if (bone.parent && bone.parent !== this.root) _m.premultiply(_m2.copy(bone.parent.matrixWorld).invert());
      _m.decompose(bone.position, bone.quaternion, bone.scale);
    }
  }

  /** Every custom-pose value at rest (radians). */
  static restAdjust() {
    return { headTurn: 0, headNod: 0, headTilt: 0, bodyTwist: 0, bodyLean: 0, bodySide: 0, lArmRaise: 0, lArmFwd: 0, lElbow: 0, rArmRaise: 0, rArmFwd: 0, rElbow: 0 };
  }

  get hasArms() { return !!(this.arms?.L.shoulder && this.arms.L.elbow && this.arms.R.shoulder && this.arms.R.elbow); }

  /** Turn a joint about a world-space axis, whatever its parents are doing. */
  worldSpin(bone, axis, angle) {
    bone.getWorldQuaternion(_wq);
    _q.setFromAxisAngle(axis, angle);
    bone.quaternion.multiply(_t.copy(_wq).invert().multiply(_q).multiply(_wq));
    bone.updateWorldMatrix(false, true);
  }

  /** Upper arm up / forward and elbow fold, working from wherever the arm currently points. */
  applyArm(arm, raise, forward, bend) {
    if (!arm.shoulder || !arm.elbow || (!raise && !forward && !bend)) return;
    const dir = (from, to) => _d.setFromMatrixPosition(to.matrixWorld).sub(_v.setFromMatrixPosition(from.matrixWorld)).normalize();
    if (raise) {
      _axis.crossVectors(dir(arm.shoulder, arm.elbow), _up);
      if (_axis.lengthSq() > 1e-8) this.worldSpin(arm.shoulder, _axis.normalize(), raise);
    }
    if (forward) {
      _axis.crossVectors(dir(arm.shoulder, arm.elbow), _fwd);
      if (_axis.lengthSq() > 1e-8) this.worldSpin(arm.shoulder, _axis.normalize(), forward);
    }
    if (bend && arm.hand) {
      const upper = dir(arm.shoulder, arm.elbow).clone(), fore = dir(arm.elbow, arm.hand).clone();
      _axis.crossVectors(upper, fore);                       // the plane the elbow already bends in
      if (_axis.lengthSq() < 1e-4) _axis.crossVectors(fore, _fwd); // straight arm: fold it forward
      if (_axis.lengthSq() > 1e-8) this.worldSpin(arm.elbow, _axis.normalize(), bend);
    }
  }

  /** Head, torso and arm adjustments, applied on top of the animation frame. */
  applyAdjust() {
    const a = this.adjust;
    const turn = (bone, yaw, pitch, roll) => {
      const ax = bone && this.axes.get(bone);
      if (!ax) return;
      if (yaw) bone.quaternion.multiply(_q.setFromAxisAngle(ax.up, yaw));
      if (pitch) bone.quaternion.multiply(_q.setFromAxisAngle(ax.right, pitch));
      if (roll) bone.quaternion.multiply(_q.setFromAxisAngle(ax.fwd, roll));
    };
    const n = this.spineBones.length || 1;
    if (this.torso) this.bendTorso(a.bodyTwist, a.bodyLean, a.bodySide || 0);
    else for (const b of this.spineBones) turn(b, a.bodyTwist / n, a.bodyLean / n, (a.bodySide || 0) / n);
    const share = this.neckBone && this.neckBone !== this.headBone ? 0.35 : 0;
    if (share) turn(this.neckBone, a.headTurn * share, a.headNod * share, a.headTilt * share);
    turn(this.headBone, a.headTurn * (1 - share), a.headNod * (1 - share), a.headTilt * (1 - share));
    if (this.arms && (a.lArmRaise || a.lArmFwd || a.lElbow || a.rArmRaise || a.rArmFwd || a.rElbow)) {
      this.root.updateMatrixWorld(true); // arm directions are read in world space
      this.applyArm(this.arms.L, a.lArmRaise, a.lArmFwd, a.lElbow);
      this.applyArm(this.arms.R, a.rArmRaise, a.rArmFwd, a.rElbow);
    }
  }

  /** Head turn / nod (radians) that points the face at a world position, or null without a head joint. */
  aimHeadAt(point) {
    const head = this.headBone, ax = head && this.axes.get(head);
    if (!ax) return null;
    const saved = { ...this.adjust };
    this.adjust.headTurn = 0; this.adjust.headNod = 0;
    this.applyPose();
    const W = head.getWorldQuaternion(new THREE.Quaternion());
    const r = ax.right.clone().applyQuaternion(W), u = ax.up.clone().applyQuaternion(W), f = ax.fwd.clone().applyQuaternion(W);
    const d = point.clone().sub(head.getWorldPosition(new THREE.Vector3())).normalize();
    Object.assign(this.adjust, saved);
    this.applyPose();
    const clamp = (v, m) => Math.max(-m, Math.min(m, v));
    return { headTurn: clamp(Math.atan2(d.dot(r), d.dot(f)), 1.2), headNod: clamp(-Math.asin(clamp(d.dot(u), 1)), 0.7) };
  }

  setPartAlpha(part, mode) {
    part.alpha = mode;
    const m = part.material;
    m.transparent = mode === 'blend';
    m.alphaTest = mode === 'cutout' ? 0.3 : 0;
    m.depthWrite = true;
    m.needsUpdate = true;
  }

  setDoubleSided(on) {
    // parts the model itself marks double-sided (hair cards, thin cloth) always are
    for (const p of this.parts) { p.material.side = on || p.twoSided ? THREE.DoubleSide : THREE.FrontSide; p.material.needsUpdate = true; }
  }

  /** Match a clip's tracks to this skeleton's bones (done once per clip). */
  mapClip(clip) {
    if (clip && !clip.boneMap) {
      clip.boneMap = new Int32Array(clip.hashes.length);
      for (let i = 0; i < clip.hashes.length; i++) clip.boneMap[i] = this.boneByHash.get(clip.hashes[i] >>> 0) ?? -1;
    }
    return clip;
  }

  setClip(clip) { this.clip = this.mapClip(clip); }

  /** Put the bones where a clip has them at a moment (bones the clip does not move are left alone). */
  sampleClip(clip, time) {
    const bones = this.bones, t = Math.min(Math.max(time, 0), clip.duration), map = clip.boneMap;
    for (let k = 0; k < map.length; k++) {
      const bi = map[k];
      if (bi < 0) continue;
      const mask = clip.sample(k, t, T, R, S);
      const b = bones[bi];
      if (!b) continue; // a clip mapped for another skeleton (the last skin's idle, for a moment after a switch)
      if (mask & 1) b.position.set(-T[0], T[1], T[2]);
      if (mask & 2) b.quaternion.set(R[0], -R[1], -R[2], R[3]);
      if (mask & 4) b.scale.set(S[0], S[1], S[2]);
    }
  }

  /** Bind pose + animation sample at this.time + manual bone tweaks. */
  applyPose() { this.poseFrom(this.clip, this.time); }

  /**
   * Pose from any clip at any moment. With next = { clip, time, weight } the pose is part-way
   * into a second clip (weight 0..1), which is how one animation flows into another.
   */
  poseFrom(clip, time, next = null) {
    const bones = this.bones, n = bones.length;
    const rest = () => {
      for (let i = 0; i < n; i++) { const b = bones[i], bind = this.bind[i]; b.position.copy(bind.p); b.quaternion.copy(bind.q); b.scale.copy(bind.s); }
    };
    rest();
    if (clip) this.sampleClip(this.mapClip(clip), time);
    if (next && next.clip && next.weight > 0) {
      const P = (this._mixP ??= new Float32Array(n * 3)), Q = (this._mixQ ??= new Float32Array(n * 4)), Sc = (this._mixS ??= new Float32Array(n * 3));
      for (let i = 0; i < n; i++) { bones[i].position.toArray(P, i * 3); bones[i].quaternion.toArray(Q, i * 4); bones[i].scale.toArray(Sc, i * 3); }
      rest();
      this.sampleClip(this.mapClip(next.clip), next.time);
      const w = Math.min(1, next.weight), u = 1 - w;
      for (let i = 0; i < n; i++) {
        const b = bones[i];
        b.position.set(P[i * 3] * u + b.position.x * w, P[i * 3 + 1] * u + b.position.y * w, P[i * 3 + 2] * u + b.position.z * w);
        b.scale.set(Sc[i * 3] * u + b.scale.x * w, Sc[i * 3 + 1] * u + b.scale.y * w, Sc[i * 3 + 2] * u + b.scale.z * w);
        _mix.fromArray(Q, i * 4).slerp(b.quaternion, w);
        b.quaternion.copy(_mix);
      }
    }
    if (this.clothSway && this.swayTime != null) this.applySway(this.swayTime);
    this.applyAdjust();
    this.applyTweaks(false);
    this.applyDriven();
    this.root.updateMatrixWorld(true);
  }

  /** The user's own joint turns. Those of driven joints go on after the joints are driven, or they would be lost. */
  applyTweaks(drivenOnes) {
    const bones = this.bones;
    for (const [i, q] of this.tweaks) {
      if (!bones[i] || !!this.drivenBones?.has(i) !== drivenOnes) continue;
      // remember what the animation alone produced, so a gizmo edit can be turned back into a tweak
      (this.animRotation[i] ??= new THREE.Quaternion()).copy(bones[i].quaternion);
      bones[i].quaternion.multiply(q);
    }
  }

  /**
   * Joints the game turns or moves to follow other joints (Deadlock bone constraints, see glbhero.js): some custom
   * models hang their body on a second skeleton that copies the animated one this way.
   */
  applyDriven() {
    if (!this.driven?.length) return;
    this.root.updateMatrixWorld(true);
    for (const d of this.driven) {
      const b = this.bones[d.bone];
      b.parent.updateWorldMatrix(true, false);
      for (const t of d.targets) this.bones[t.bone].updateWorldMatrix(true, false);
      if (d.type === 'orient') {
        const t = d.targets[0];
        this.bones[t.bone].getWorldQuaternion(_wq);
        b.parent.getWorldQuaternion(_t).invert();
        b.quaternion.copy(_t).multiply(_wq).multiply(_q.fromArray(t.q)).normalize();
      } else {
        _axis.set(0, 0, 0);
        for (const t of d.targets) _axis.addScaledVector(_v.fromArray(t.v).applyMatrix4(this.bones[t.bone].matrixWorld), t.weight / d.total);
        b.position.copy(b.parent.worldToLocal(_axis));
      }
    }
    this.applyTweaks(true);
  }

  /**
   * Cloth sway, standing in for the game's cloth physics on a hero standing still: every chain of cloth bones (coat,
   * cape, tail, skirt, hair...) swings gently, a slow wave running from the chain's root to its tip, each chain on
   * its own phase. Rotations add up down the chain, so tips move most (a few degrees). It depends on time alone, so
   * a frame looks the same in the preview and in the export.
   */
  applySway(t) {
    if (!this.cloth) {
      const re = /(coat|cape|cloak|cloth|skirt|tail|robe|scarf|tassel|ribbon|ponytail|braid|sash|hair|flap|drape|tie_|necktie|apron|belt_?(?:end|tip))/i;
      const skip = /iktarget|_end$|end_|helper|twist|root/i;
      const isCloth = (b) => b?.isBone && re.test(b.name || '') && !skip.test(b.name || '');
      const index = new Map(this.bones.map((b, i) => [b, i]));
      this.cloth = [];
      for (let i = 0; i < this.bones.length; i++) {
        const b = this.bones[i];
        if (!isCloth(b)) continue;
        let depth = 1, top = b;
        while (isCloth(top.parent)) { depth++; top = top.parent; }
        // one phase per chain, from its top bone's name, so each chain swings on its own
        let h = 0; for (const c of top.name) h = (h * 31 + c.charCodeAt(0)) >>> 0;
        this.cloth.push({ i, depth, phase: (h % 1000) / 1000 * Math.PI * 2, top: index.get(top) });
      }
    }
    const D = Math.PI / 180;
    for (const c of this.cloth) {
      const b = this.bones[c.i];
      const lag = c.depth * 0.55; // the wave reaches lower bones a little later
      const swing = Math.sin(t * 2.3 + c.phase - lag) * 3.5 + Math.sin(t * 3.7 + c.phase * 1.7 - lag) * 1.5;
      const sway = Math.sin(t * 1.6 + c.phase * 0.6 - lag) * 2.5;
      _q.setFromEuler(_euler.set(swing * D, 0, sway * D));
      b.quaternion.multiply(_q);
    }
  }

  /** Call before a gizmo starts rotating a bone: makes sure the bone has a tweak slot. */
  beginTweak(boneIndex) {
    if (!this.tweaks.has(boneIndex)) {
      this.tweaks.set(boneIndex, new THREE.Quaternion());
      (this.animRotation[boneIndex] ??= new THREE.Quaternion()).copy(this.bones[boneIndex].quaternion);
    }
  }

  /** Call after the gizmo changed bone.quaternion: stores the edit relative to the animation. */
  commitTweak(boneIndex) {
    const base = this.animRotation[boneIndex];
    if (!base) return;
    this.tweaks.get(boneIndex).copy(base).invert().multiply(this.bones[boneIndex].quaternion).normalize();
  }

  clearTweak(boneIndex) {
    if (boneIndex == null) this.tweaks.clear(); else this.tweaks.delete(boneIndex);
    this.applyPose();
  }

  /**
   * Clean up the skin for the pose that is about to be shown.
   * strength 0 switches back to plain game skinning (also used for quick preview tiles).
   */
  refine(strength = 1) {
    if (!this.fix || strength <= 0.001) { this.showRefined(false); return; }
    if (this.fixDirty) {
      this.fixDirty = false;
      const groups = this.mesh.geometry.groups;
      this.fix.build(this.parts.map((p, i) => (p.material.visible ? [groups[i].start, groups[i].count] : null)).filter(Boolean));
    }
    const inv = this.skeleton.boneInverses, mats = this.boneMats;
    for (let i = 0; i < this.bones.length; i++) {
      _m.multiplyMatrices(this.bones[i].matrixWorld, inv[i]);
      mats.set(_m.elements, i * 16);
    }
    this.fix.compute(mats, this.finePos.array, this.fineNor.array, strength);
    this.finePos.needsUpdate = true; this.fineNor.needsUpdate = true;
    this.fineMesh.geometry.boundingSphere = null;
    this.showRefined(true);
  }

  showRefined(on) {
    if (!this.fineMesh) return;
    this.fineMesh.visible = on; this.mesh.visible = !on;
  }

  get refined() { return !!this.fineMesh?.visible; }

  /** The mesh that is currently drawn (for picking). */
  get shownMesh() { return this.refined ? this.fineMesh : this.mesh; }

  /** Call after showing / hiding a part: the clean-up pass only works on what is visible. */
  partsChanged() { this.fixDirty = true; }

  /**
   * How hard the current pose strains the skin: joints that share a lot of skin and are turned
   * far apart score high. Lower means the body deforms cleanly.
   */
  poseStress() {
    if (!this.pairs) return 0;
    const inv = this.skeleton.boneInverses, q = this.pairQuat;
    for (const i of this.pairJoints) q[i].setFromRotationMatrix(_m.multiplyMatrices(this.bones[i].matrixWorld, inv[i]));
    let total = 0;
    for (const [a, b, c] of this.pairs) {
      const ang = 2 * Math.acos(Math.min(1, Math.abs(q[a].dot(q[b]))));
      total += c * ang * ang;
    }
    return total;
  }

  /** Joints that deform at least one visible part. */
  activeBones() {
    const out = new Set();
    for (const p of this.parts) if (p.material.visible && p.bones) for (const b of p.bones) out.add(b);
    return out.size ? out : this.deformBones;
  }

  /** World-space bounds of the current pose, estimated from the skinning bones. */
  poseBounds(target = new THREE.Box3()) {
    target.makeEmpty();
    if (!this.bones.length) return target.copy(this.bindBox).applyMatrix4(this.root.matrixWorld);
    for (const i of this.activeBones()) {
      _v.setFromMatrixPosition(this.bones[i].matrixWorld);
      target.expandByPoint(_v);
    }
    if (target.isEmpty()) return target.copy(this.bindBox);
    return target.expandByScalar(this.height * 0.06);
  }

  /** Vertex indices of the visible body parts (effect meshes left out), at most `max` of them, evenly spread. */
  bodySample(max = 5000) {
    const key = this.parts.map((p) => (p.material.visible && !p.isEffect ? 1 : 0)).join('');
    if (this._sampleKey === key) return this._sample;
    const geo = this.mesh.geometry, idx = geo.index.array;
    const pick = (test) => {
      const seen = new Uint8Array(geo.attributes.position.count), list = [];
      for (const g of geo.groups) {
        if (!test(this.parts[g.materialIndex])) continue;
        for (let k = g.start; k < g.start + g.count; k++) { const v = idx[k]; if (!seen[v]) { seen[v] = 1; list.push(v); } }
      }
      return list;
    };
    let list = pick((p) => p.material.visible && !p.isEffect);
    if (!list.length) list = pick((p) => p.material.visible);
    if (!list.length) list = pick(() => true);
    const step = Math.max(1, Math.ceil(list.length / max));
    this._sample = list.filter((_, i) => i % step === 0);
    this._sampleKey = key;
    return this._sample;
  }

  /**
   * Where the body is in the current pose, in world space, measured from the visible body itself so that
   * every skin frames the same way whatever its size and proportions (big heads, small bodies, hats, floating):
   *   feet, knee, pelvis, chest, chin, eyes, headTop  heights of the body's landmarks
   *   top     highest point of the body (raised weapons, ears and hats included)
   *   center  middle of the body seen from above; head: position of the head
   * The lowest and highest 0.5% of points are ignored, so a stray bit of mesh can't stretch it.
   */
  landmarks() {
    const sample = this.bodySample(), n = sample.length;
    const xs = new Float32Array(n), ys = new Float32Array(n), zs = new Float32Array(n);
    // straight from the joints of the current pose (the smoothed copy can lag behind while a video scrubs)
    const toWorld = this.mesh.matrixWorld;
    for (let i = 0; i < n; i++) {
      const v = sample[i];
      if (this.mesh.isSkinnedMesh) this.mesh.getVertexPosition(v, _v); else _v.fromBufferAttribute(this.mesh.geometry.attributes.position, v);
      _v.applyMatrix4(toWorld);
      xs[i] = _v.x; ys[i] = _v.y; zs[i] = _v.z;
    }
    const pct = (arr, q) => { const s = Float32Array.from(arr).sort(); return s[Math.min(s.length - 1, Math.max(0, Math.round(q * (s.length - 1))))]; };
    const feet = pct(ys, 0.005), top = pct(ys, 0.995);
    const center = { x: pct(xs, 0.5), z: pct(zs, 0.5) };
    const span = Math.max(1e-3, top - feet);
    const y = (bone) => (bone ? _b1.setFromMatrixPosition(bone.matrixWorld).y : NaN);
    const inBody = (h) => Number.isFinite(h) && h > feet && h < top + span * 0.05;

    // the head: its bone if it sits inside the body, else the top of the body
    let head = null;
    if (this.headBone && inBody(y(this.headBone))) head = new THREE.Vector3().setFromMatrixPosition(this.headBone.matrixWorld);
    // top of the head: the highest points close to the head (hair, hats and horns count, a raised sword does not)
    let headTop = top;
    if (head) {
      const r = span * 0.2, near = [];
      for (let i = 0; i < n; i++) if (ys[i] > head.y && Math.hypot(xs[i] - head.x, zs[i] - head.z) < r) near.push(ys[i]);
      if (near.length > 10) headTop = pct(near, 0.998);
    }
    const H = Math.max(1e-3, headTop - feet);
    // the reference body: where these landmarks sit on an average League character, in heights of feet-to-head-top
    const ref = Character.REF;
    const at = (k) => feet + ref[k] * H;
    let chin = this.neckBone && inBody(y(this.neckBone)) ? y(this.neckBone) : head ? head.y : at('chin');
    let pelvis = this.pelvisBone && inBody(y(this.pelvisBone)) ? y(this.pelvisBone) : at('pelvis');
    // landmarks must stack in order; anything out of place falls back to the reference body
    if (!(chin > feet + 0.4 * H && chin < headTop)) chin = at('chin');
    if (!(pelvis > feet + 0.15 * H && pelvis < chin - 0.1 * H)) pelvis = at('pelvis');
    // chest bones sit anywhere from the hips to the collar depending on the rig, so the chest is placed
    // between waist and chin like on the reference body
    const chest = pelvis + (chin - pelvis) * ((ref.chest - ref.pelvis) / (ref.chin - ref.pelvis));
    const knee = feet + (pelvis - feet) * (ref.knee / ref.pelvis);
    const eyes = chin + (headTop - chin) * ((ref.eyes - ref.chin) / (1 - ref.chin));
    return { feet, knee, pelvis, chest, chin, eyes, headTop, top: Math.max(top, headTop), center, head: head || new THREE.Vector3(center.x, (chin + headTop) / 2, center.z), height: H };
  }

  dispose() {
    this.mesh.geometry.dispose();
    this.fineMesh?.geometry.dispose();
    const seen = new Set();
    // the colour texture and, for Deadlock heroes, the normal and ORM maps (these stayed on the GPU after every switch)
    for (const p of this.parts) {
      for (const t of [p.texture, p.material.normalMap, p.material.roughnessMap, p.material.metalnessMap, p.material.aoMap]) {
        if (t && !seen.has(t) && !t.userData?.shared) { seen.add(t); t.dispose(); }
      }
      p.material.dispose();
    }
    if (this.skeleton) this.skeleton.dispose();
  }
}
