//! The game's own rig for an agent, from what AnimeStudio exports of the installed game: the character's model
//! (`<Animator>.fbx`: skeleton, body, hair and the face with its bones) and its animation clips (Unity `.anim`).
//!
//! A mod's vertices keep slots into each part's bone palette: the bone list of the game renderer the part replaces.
//! Which renderer that is is found by voting (each mod vertex looks up the nearest vertex of the game's mesh and its
//! slot gets that vertex's bones): the renderer whose list agrees with the votes names every slot's bone
//! (`slot_bones`); without one, the vote does.
//!
//! Space: the FBX holds right-handed, +Y up, facing +Z metres (AnimeStudio mirrors Unity's X), which is Huss's
//! space at ZZZ_SCALE units per metre. Unity clips are mirrored the same way: t (-x, y, z), q (x, -y, -z, w).

use crate::fbx::{self, Geometry};
use crate::mesh::ZZZ_SCALE;
use huss_core::anim::{Clip, Interp, Keys, MorphTrack, Track};
use huss_core::model::Bone;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

type M = [f64; 16];

fn ident() -> M {
    let mut m = [0.0; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
    m
}
fn mul(a: &M, b: &M) -> M {
    let mut o = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    o
}
fn xform(m: &M, p: [f64; 3]) -> [f64; 3] {
    [m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12], m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13], m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14]]
}
fn rotate(m: &M, p: [f64; 3]) -> [f64; 3] {
    [m[0] * p[0] + m[4] * p[1] + m[8] * p[2], m[1] * p[0] + m[5] * p[1] + m[9] * p[2], m[2] * p[0] + m[6] * p[1] + m[10] * p[2]]
}
/// Inverse of a rigid transform with scale (rotation*scale in the 3x3), via the general 3x3 inverse.
fn inverse(m: &M) -> M {
    let a = [[m[0], m[4], m[8]], [m[1], m[5], m[9]], [m[2], m[6], m[10]]];
    let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0]) + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    let d = if det.abs() > 1e-20 { 1.0 / det } else { 0.0 };
    let i = [
        [(a[1][1] * a[2][2] - a[1][2] * a[2][1]) * d, (a[0][2] * a[2][1] - a[0][1] * a[2][2]) * d, (a[0][1] * a[1][2] - a[0][2] * a[1][1]) * d],
        [(a[1][2] * a[2][0] - a[1][0] * a[2][2]) * d, (a[0][0] * a[2][2] - a[0][2] * a[2][0]) * d, (a[0][2] * a[1][0] - a[0][0] * a[1][2]) * d],
        [(a[1][0] * a[2][1] - a[1][1] * a[2][0]) * d, (a[0][1] * a[2][0] - a[0][0] * a[2][1]) * d, (a[0][0] * a[1][1] - a[0][1] * a[1][0]) * d],
    ];
    let t = [m[12], m[13], m[14]];
    let mut o = ident();
    for r in 0..3 {
        for c in 0..3 {
            o[c * 4 + r] = i[r][c];
        }
        o[12 + r] = -(i[r][0] * t[0] + i[r][1] * t[1] + i[r][2] * t[2]);
    }
    o
}
fn quat_mat(q: [f64; 4]) -> M {
    let [x, y, z, w] = q;
    let mut m = ident();
    m[0] = 1.0 - 2.0 * (y * y + z * z);
    m[1] = 2.0 * (x * y + z * w);
    m[2] = 2.0 * (x * z - y * w);
    m[4] = 2.0 * (x * y - z * w);
    m[5] = 1.0 - 2.0 * (x * x + z * z);
    m[6] = 2.0 * (y * z + x * w);
    m[8] = 2.0 * (x * z + y * w);
    m[9] = 2.0 * (y * z - x * w);
    m[10] = 1.0 - 2.0 * (x * x + y * y);
    m
}
fn axis(i: usize, deg: f64) -> M {
    let h = deg.to_radians() / 2.0;
    let mut q = [0.0, 0.0, 0.0, h.cos()];
    q[i] = h.sin();
    quat_mat(q)
}
/// FBX euler (degrees, order XYZ: X applied first).
fn euler(r: [f64; 3]) -> M {
    mul(&axis(2, r[2]), &mul(&axis(1, r[1]), &axis(0, r[0])))
}
fn trs(t: [f64; 3], r: &M, s: [f64; 3]) -> M {
    let mut m = *r;
    for k in 0..3 {
        m[k] *= s[0];
        m[4 + k] *= s[1];
        m[8 + k] *= s[2];
    }
    m[12] = t[0];
    m[13] = t[1];
    m[14] = t[2];
    m
}
fn len3(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}
/// (t, quaternion xyzw, s) of a matrix without shear.
fn decompose(m: &M) -> ([f64; 3], [f64; 4], [f64; 3]) {
    let s = [len3([m[0], m[1], m[2]]), len3([m[4], m[5], m[6]]), len3([m[8], m[9], m[10]])];
    let r = |c: usize, k: usize| m[c * 4 + k] / s[c].max(1e-12);
    let (m00, m11, m22) = (r(0, 0), r(1, 1), r(2, 2));
    let tr = m00 + m11 + m22;
    let q = if tr > 0.0 {
        let w = (tr + 1.0).sqrt() * 2.0;
        [(r(1, 2) - r(2, 1)) / w, (r(2, 0) - r(0, 2)) / w, (r(0, 1) - r(1, 0)) / w, w / 4.0]
    } else if m00 > m11 && m00 > m22 {
        let w = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [w / 4.0, (r(1, 0) + r(0, 1)) / w, (r(2, 0) + r(0, 2)) / w, (r(1, 2) - r(2, 1)) / w]
    } else if m11 > m22 {
        let w = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [(r(1, 0) + r(0, 1)) / w, w / 4.0, (r(2, 1) + r(1, 2)) / w, (r(2, 0) - r(0, 2)) / w]
    } else {
        let w = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [(r(2, 0) + r(0, 2)) / w, (r(2, 1) + r(1, 2)) / w, w / 4.0, (r(0, 1) - r(1, 0)) / w]
    };
    ([m[12], m[13], m[14]], q, s)
}

/// One of the game's meshes, in Huss space, one vertex per distinct corner.
#[derive(Debug, Clone, Default)]
pub struct RigMesh {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Vertex colours (red: the outline's width, 128 as drawn).
    pub colors: Vec<[u8; 4]>,
    /// Triangles, wound as Huss draws them.
    pub indices: Vec<u32>,
    /// Per vertex: (bone index, weight), heaviest first.
    pub skin: Vec<Vec<(u16, f32)>>,
    /// Blend shapes: name and (vertex, offset) for each vertex it moves.
    pub shapes: Vec<(String, Vec<(u32, [f32; 3])>)>,
    /// The scale its renderer draws it at (1 but for the weapons): a mod's buffer for it is this much smaller.
    pub scale: f32,
    /// How its renderer is turned against most of the rig's (column-major 3x3), when it is: a mod's buffer for it is
    /// in that renderer's own space (Alice's swimwear body is stored upright where the rest lie on their backs).
    pub turn: Option<[f32; 9]>,
    /// Its submeshes, one per material slot: (slot, first index, index count) into `indices`.
    pub subs: Vec<(u32, u32, u32)>,
    /// The renderer's bone list, as the game skins it (a vertex's blend index is a place in it): the bone index of
    /// each, `u16::MAX` for one this rig lacks. Empty when the rig does not know it (meshes from the FBX).
    pub palette: Vec<u16>,
    /// Where its renderer stands in the rig (column-major, metres, its scale taken out as `scale` says): the mesh's
    /// own points (as a mod's buffer for it has them) go to `positions` through it.
    pub at: [f64; 16],
    /// Per palette slot, where that bone puts the mesh's own points in the rig's bind pose (the bone's bind times
    /// the renderer's bind pose for it, as `at`): `at` itself but for a renderer bound where the rig binds its bones
    /// otherwise (a weapon skinned away from the hand bone the body binds). Empty when the rig does not know it.
    pub slots: Vec<Option<[f64; 16]>>,
    /// Known from the replay's draw table alone (`add_table_renderers`): its bones, no vertices of the game's.
    pub from_table: bool,
}

#[derive(Clone)]
pub struct GameRig {
    pub bones: Vec<Bone>,
    pub meshes: Vec<RigMesh>,
    /// Unity's path hash (crc32 of "Bip001/Bip001 Pelvis/...") -> bone index, for clips.
    pub paths: HashMap<u32, usize>,
}

fn crc32(s: &str) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(s.as_bytes());
    c.sum()
}

/// Reads the character FBX AnimeStudio exported.
pub fn load_fbx(path: &Path) -> Result<GameRig, String> {
    load_rig(path, &[])
}

/// A mesh as AnimeStudio dumps it (`--types Mesh --export_type JSON`): Unity's own data, turned into FBX space
/// (x mirrored) the way AnimeStudio's FBX export turns it. Its skin clusters name bones by the crc32 of their
/// path (as clips do) until `load_rig` finds them; `bindposes` are Unity's, mirrored the same way.
pub struct JsonMesh {
    pub name: String,
    pub geometry: Geometry,
    bone_hashes: Vec<u32>,
    bindposes: Vec<M>,
}

/// Reads a mesh AnimeStudio dumped as JSON. `name` is the renderer it belongs to (the dump's file is named
/// after the mesh, or `SeparateMesh_<Animator>_<mesh>` for meshes the game keeps apart from their character).
pub fn read_mesh_json(bytes: &[u8]) -> Result<JsonMesh, String> {
    let d: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| format!("mesh JSON: {e}"))?;
    let f = |k: &str| -> Vec<f64> { d[k].as_array().map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect()).unwrap_or_default() };
    let full = d["m_Name"].as_str().unwrap_or_default();
    let name = match full.strip_prefix("SeparateMesh_").and_then(|r| r.split_once("_Model_")) {
        Some((_, renderer)) => renderer.to_string(),
        None => full.to_string(),
    };
    let n = d["m_VertexCount"].as_u64().unwrap_or(0) as usize;
    let (v, nr, uv, col) = (f("m_Vertices"), f("m_Normals"), f("m_UV0"), f("m_Colors"));
    // the face's own shade line where its shadow map does not rule: a threshold per vertex in its fourth UVs
    let uv3 = if name.to_lowercase().ends_with("_face") { f("m_UV3") } else { Vec::new() };
    if n == 0 || v.len() < n * 3 {
        return Err(format!("mesh {name} has no vertices"));
    }
    let (vs, ns, us, cs) = (v.len() / n, nr.len() / n, uv.len() / n, col.len() / n);
    let idx: Vec<usize> = d["m_Indices"].as_array().map(|a| a.iter().map(|x| x.as_u64().unwrap_or(0) as usize).collect()).unwrap_or_default();
    let mut g = Geometry { points: (0..n).map(|i| [-v[i * vs], v[i * vs + 1], v[i * vs + 2]]).collect(), ..Default::default() };
    // every submesh's triangles (mirroring x turns them round), its index as the material slot
    for (slot, sm) in d["m_SubMeshes"].as_array().into_iter().flatten().enumerate() {
        let first = sm["firstByte"].as_u64().unwrap_or(0) as usize / 2;
        let count = sm["indexCount"].as_u64().unwrap_or(0) as usize;
        let base = sm["baseVertex"].as_u64().unwrap_or(0) as usize;
        for t in idx.get(first..first + count).unwrap_or(&[]).chunks_exact(3) {
            let poly = vec![t[2] + base, t[1] + base, t[0] + base];
            if poly.iter().any(|&p| p >= n) {
                continue;
            }
            for &p in &poly {
                g.normals.push(if ns >= 3 { [-nr[p * ns], nr[p * ns + 1], nr[p * ns + 2]] } else { [0.0, 0.0, 1.0] });
                g.uvs.push(if us >= 2 { [uv[p * us], uv[p * us + 1]] } else { [0.0; 2] });
                if cs >= 4 {
                    let mut c = [col[p * cs], col[p * cs + 1], col[p * cs + 2], col[p * cs + 3]];
                    // kept in green (the face shader does not read it; under 16 marks the eye layers, so never that low)
                    let by_map = ((c[2] * 255.0).round() as u32) & 16 != 0;
                    if uv3.len() >= n * 2 && !by_map && c[1] * 255.0 >= 16.0 {
                        c[1] = uv3[p * (uv3.len() / n)].clamp(17.0 / 255.0, 1.0);
                    }
                    g.colors.push(c);
                }
            }
            g.polys.push(poly);
            g.materials.push(slot as i64);
        }
    }
    // skin: one cluster per bone the mesh names
    let bone_hashes: Vec<u32> = d["m_BoneNameHashes"].as_array().map(|a| a.iter().map(|x| x.as_u64().unwrap_or(0) as u32).collect()).unwrap_or_default();
    let mut clusters: Vec<fbx::Cluster> = bone_hashes.iter().map(|&h| fbx::Cluster { bone: h as i64, ..Default::default() }).collect();
    for (p, s) in d["m_Skin"].as_array().into_iter().flatten().enumerate() {
        let (w, b) = (&s["weight"], &s["boneIndex"]);
        for k in 0..4 {
            let (w, b) = (w[k].as_f64().unwrap_or(0.0), b[k].as_u64().unwrap_or(0) as usize);
            if w > 0.0
                && let Some(c) = clusters.get_mut(b)
            {
                c.indexes.push(p as i64);
                c.weights.push(w);
            }
        }
    }
    g.clusters = clusters;
    let mirror = [-1.0, 1.0, 1.0, 1.0];
    let bindposes = d["m_BindPose"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| {
            let mut m = [0.0; 16];
            for r in 0..4 {
                for c in 0..4 {
                    m[c * 4 + r] = b[format!("M{c}{r}")].as_f64().unwrap_or(0.0) * mirror[r] * mirror[c];
                }
            }
            m
        })
        .collect();
    // blend shapes: each channel's (last) frame, offsets mirrored like the points
    let sh = &d["m_Shapes"];
    let (verts, frames) = (sh["vertices"].as_array().cloned().unwrap_or_default(), sh["shapes"].as_array().cloned().unwrap_or_default());
    for ch in sh["channels"].as_array().into_iter().flatten() {
        let fi = (ch["frameIndex"].as_u64().unwrap_or(0) + ch["frameCount"].as_u64().unwrap_or(1).max(1) - 1) as usize;
        let Some(fr) = frames.get(fi) else { continue };
        let (first, count) = (fr["firstVertex"].as_u64().unwrap_or(0) as usize, fr["vertexCount"].as_u64().unwrap_or(0) as usize);
        let mut shape = fbx::Shape { name: ch["name"].as_str().unwrap_or_default().to_string(), ..Default::default() };
        for sv in verts.get(first..first + count).unwrap_or(&[]) {
            let x = &sv["vertex"];
            shape.indexes.push(sv["index"].as_u64().unwrap_or(0) as usize);
            shape.deltas.push([-x["X"].as_f64().unwrap_or(0.0), x["Y"].as_f64().unwrap_or(0.0), x["Z"].as_f64().unwrap_or(0.0)]);
        }
        g.shapes.push(shape);
    }
    Ok(JsonMesh { name, geometry: g, bone_hashes, bindposes })
}

/// Reads the character FBX AnimeStudio exported, with `extra` meshes (from JSON dumps) put on the empty
/// nodes the FBX keeps for the renderers it could not find meshes for.
pub fn load_rig(path: &Path, extra: &[JsonMesh]) -> Result<GameRig, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut scene = fbx::scene(&fbx::parse(&bytes)?)?;
    // the weapon's own bones (under the hands) and renderers, beside the agent's
    if let Ok(wb) = std::fs::read(path.with_file_name(WEAPON_FBX))
        && let Ok(ws) = fbx::parse(&wb).and_then(|p| fbx::scene(&p))
    {
        graft(&mut scene, &ws);
    }
    let by_id: HashMap<i64, usize> = scene.models.iter().enumerate().map(|(i, m)| (m.id, i)).collect();
    let kids = |id: Option<i64>| -> Vec<usize> { scene.models.iter().enumerate().filter(|(_, m)| m.parent == id).map(|(i, _)| i).collect() };
    // the Animator's root: the top node that is not a mesh
    let root = *kids(None).iter().find(|&&i| scene.models[i].kind != "Mesh").ok_or("The FBX has no character in it")?;

    // local and world (metres) of every model, from its Lcl transform
    let n = scene.models.len();
    let local: Vec<M> = scene.models.iter().map(|m| trs(m.t, &mul(&euler(m.pre), &euler(m.r)), m.s)).collect();
    let mut world = vec![ident(); n];
    let mut order = vec![root];
    let mut q = 0;
    while q < order.len() {
        let i = order[q];
        q += 1;
        world[i] = match scene.models[i].parent.and_then(|p| by_id.get(&p)) {
            Some(&p) if i != root => mul(&world[p], &local[i]),
            _ => local[i],
        };
        order.extend(kids(Some(scene.models[i].id)));
    }

    // the JSON meshes, on their renderers' empty nodes; their clusters' bones by path hash
    let mut drawn_scaled: HashMap<usize, f32> = HashMap::new();
    // each dumped mesh's bone list (bone model ids, in the renderer's order), by its geometry id
    let mut palettes: HashMap<i64, Vec<Option<i64>>> = HashMap::new();
    // and each one's bind poses, in the same order
    let mut bindposes: HashMap<i64, Vec<M>> = HashMap::new();
    if !extra.is_empty() {
        let mut path_hash: HashMap<u32, i64> = HashMap::new();
        let mut path_of: HashMap<usize, String> = HashMap::new();
        for &i in &order {
            if i == root {
                continue;
            }
            let m = &scene.models[i];
            let p = match m.parent.and_then(|p| by_id.get(&p)).and_then(|p| path_of.get(p)) {
                Some(pp) => format!("{pp}/{}", m.name),
                None => m.name.clone(),
            };
            path_hash.insert(crc32(&p), m.id);
            path_of.insert(i, p);
        }
        let root_id = scene.models[root].id;
        let mut next_id = scene.geometries.iter().map(|g| g.id).min().unwrap_or(0).min(0) - 1;
        for jm in extra {
            // the dump wins over a mesh the FBX has too: it keeps the game's submeshes (materials)
            let Some(mi) = scene.models.iter().position(|m| m.parent == Some(root_id) && m.name == jm.name) else { continue };
            let id = scene.models[mi].id;
            scene.geometries.retain(|g| g.model != Some(id));
            let mut g = jm.geometry.clone();
            // a renderer drawn scaled (the weapons, at 2.54): skinning goes through the bind poses alone, which
            // match the dump's points, so the node's scale goes (a mod's buffer for it is the points over the scale)
            let sc = len3([world[mi][0], world[mi][1], world[mi][2]]);
            if (sc - 1.0).abs() > 1e-3 && sc > 1e-6 {
                for k in 0..12 {
                    if k % 4 != 3 {
                        world[mi][k] /= sc;
                    }
                }
                drawn_scaled.insert(mi, sc as f32);
            }
            g.id = next_id;
            next_id -= 1;
            g.model = Some(scene.models[mi].id);
            // Unity's bindpose = bone world^-1 * renderer world, so the bone's bind world = renderer world * bindpose^-1
            palettes.insert(g.id, jm.bone_hashes.iter().map(|h| path_hash.get(h).copied()).collect());
            bindposes.insert(g.id, jm.bindposes.clone());
            g.clusters = g
                .clusters
                .iter()
                .zip(&jm.bone_hashes)
                .zip(&jm.bindposes)
                .filter_map(|((c, h), bp)| {
                    let bone = *path_hash.get(h)?;
                    Some(fbx::Cluster { bone, indexes: c.indexes.clone(), weights: c.weights.clone(), link: mul(&world[mi], &inverse(bp)).to_vec() })
                })
                .collect();
            scene.models[mi].kind = "Mesh".into();
            scene.geometries.push(g);
        }
    }

    // the skeleton: everything under the root but meshes, parents first; its bind from the skin clusters
    let bone_models: Vec<usize> = order.iter().copied().filter(|&i| i != root && scene.models[i].kind != "Mesh").collect();
    let index_of: HashMap<usize, usize> = bone_models.iter().enumerate().map(|(b, &i)| (i, b)).collect();
    let mut bind: Vec<Option<M>> = vec![None; n];
    for g in &scene.geometries {
        for c in &g.clusters {
            if c.link.len() == 16
                && let Some(&i) = by_id.get(&c.bone)
            {
                bind[i] = Some(c.link.clone().try_into().unwrap());
            }
        }
    }
    let mut bw = vec![ident(); n];
    for &i in &order {
        bw[i] = match bind[i] {
            Some(m) => m,
            None => match scene.models[i].parent.and_then(|p| by_id.get(&p)) {
                Some(&p) if i != root => mul(&bw[p], &local[i]),
                _ => local[i],
            },
        };
    }
    let s = ZZZ_SCALE as f64;
    let scaled = |m: &M| {
        let mut o = *m;
        o[12] *= s;
        o[13] *= s;
        o[14] *= s;
        o
    };
    let mut bones = Vec::with_capacity(bone_models.len());
    let mut paths = HashMap::new();
    let mut path_of: HashMap<usize, String> = HashMap::new();
    for (b, &i) in bone_models.iter().enumerate() {
        let m = &scene.models[i];
        let parent = m.parent.and_then(|p| by_id.get(&p)).and_then(|p| index_of.get(p)).map(|&p| p as i32).unwrap_or(-1);
        let pw = if parent >= 0 { scaled(&bw[bone_models[parent as usize]]) } else { ident() };
        let (t, r, sc) = decompose(&mul(&inverse(&pw), &scaled(&bw[i])));
        bones.push(Bone {
            name: m.name.clone(),
            hash: huss_core::hash::elf(&m.name),
            parent,
            t: [t[0] as f32, t[1] as f32, t[2] as f32],
            r: [r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32],
            s: [sc[0] as f32, sc[1] as f32, sc[2] as f32],
        });
        let p = if parent >= 0 { format!("{}/{}", path_of[&(parent as usize)], m.name) } else { m.name.clone() };
        paths.insert(crc32(&p), b);
        path_of.insert(b, p);
    }

    // the renderers' turn (their 3x3 without scale), and the one most of them share
    let turn_of = |mi: usize| -> [f64; 9] {
        let w = &world[mi];
        let mut t = [0.0; 9];
        for c in 0..3 {
            let l = len3([w[c * 4], w[c * 4 + 1], w[c * 4 + 2]]).max(1e-12);
            for r in 0..3 {
                t[c * 3 + r] = w[c * 4 + r] / l;
            }
        }
        t
    };
    let key = |t: &[f64; 9]| t.map(|x| (x * 100.0).round() as i32);
    let mut counts: HashMap<[i32; 9], (usize, [f64; 9])> = HashMap::new();
    for g in &scene.geometries {
        if let Some(&mi) = g.model.and_then(|id| by_id.get(&id)) {
            let t = turn_of(mi);
            counts.entry(key(&t)).or_insert((0, t)).0 += 1;
        }
    }
    let common = counts.values().max_by_key(|c| c.0).map(|c| c.1);
    let meshes = scene
        .geometries
        .iter()
        .filter_map(|g| {
            let mi = *by_id.get(&g.model?)?;
            let mut m = mesh(g, &scene.models[mi].name, &world[mi], &by_id, &index_of);
            m.scale = drawn_scaled.get(&mi).copied().unwrap_or(1.0);
            // where each slot's bone (bound by whichever renderer the rig took its bind from) puts this mesh
            if let (Some(p), Some(bps)) = (palettes.get(&g.id), bindposes.get(&g.id)) {
                m.slots = p.iter().zip(bps).map(|(id, bp)| id.and_then(|id| by_id.get(&id)).map(|&i| mul(&bw[i], bp))).collect();
                rebind(&mut m, p, &by_id, &index_of);
            }
            m.palette = palettes
                .get(&g.id)
                .map(|p| p.iter().map(|id| id.and_then(|id| by_id.get(&id)).and_then(|i| index_of.get(i)).map_or(u16::MAX, |&b| b as u16)).collect())
                .unwrap_or_default();
            // this renderer's turn after undoing the common one (whose inverse is its transpose)
            if let Some(c) = common {
                let t = turn_of(mi);
                if key(&t) != key(&c) {
                    let mut o = [0f32; 9];
                    for col in 0..3 {
                        for row in 0..3 {
                            o[col * 3 + row] = (0..3).map(|k| t[k * 3 + row] * c[k * 3 + col]).sum::<f64>() as f32;
                        }
                    }
                    m.turn = Some(o);
                }
            }
            Some(m)
        })
        .collect();
    Ok(GameRig { bones, meshes, paths })
}

/// Puts a mesh where the rig's bind pose has it when that is not where its renderer stands (`slots` differ from
/// `at`): each vertex as its bones carry it (bone bind x bind pose x its own point), so the rig poses it as the game
/// does (the game skins through the bind poses alone).
fn rebind(m: &mut RigMesh, palette: &[Option<i64>], by_id: &HashMap<i64, usize>, index_of: &HashMap<usize, usize>) {
    let off = |q: &M| (0..16).any(|i| (q[i] - m.at[i]).abs() > 1e-3);
    if !m.slots.iter().flatten().any(off) {
        return;
    }
    if std::env::var("HUSS_ZZZ_DIAG").is_ok() {
        let d = m.slots.iter().flatten().flat_map(|q| (12..15).map(|i| (q[i] - m.at[i]).abs())).fold(0.0, f64::max);
        let r = m.slots.iter().flatten().flat_map(|q| (0..12).map(|i| (q[i] - m.at[i]).abs())).fold(0.0, f64::max);
        eprintln!("HUSSREBIND {} slots={} off_by={d:.3}m turn_by={r:.4}", m.name, m.slots.len());
    }
    let mut of_bone: HashMap<u16, M> = HashMap::new();
    for (id, q) in palette.iter().zip(&m.slots) {
        if let (Some(b), Some(q)) = (id.and_then(|id| by_id.get(&id)).and_then(|i| index_of.get(i)), q) {
            of_bone.insert(*b as u16, *q);
        }
    }
    let s = ZZZ_SCALE as f64;
    let back = inverse(&m.at);
    for v in 0..m.positions.len() {
        let own = xform(&back, m.positions[v].map(|x| x as f64 / s));
        let (mut w, mut sum) = ([0.0f64; 3], 0.0f64);
        for &(bn, wt) in &m.skin[v] {
            let q = of_bone.get(&bn).unwrap_or(&m.at);
            let p = xform(q, own);
            for k in 0..3 {
                w[k] += p[k] * wt as f64;
            }
            sum += wt as f64;
        }
        if sum <= 1e-9 {
            continue;
        }
        m.positions[v] = w.map(|x| (x / sum * s) as f32);
        if let Some(&(bn, _)) = m.skin[v].first()
            && let Some(q) = of_bone.get(&bn)
        {
            let nn = rotate(q, rotate(&back, m.normals[v].map(f64::from)));
            let l = len3(nn).max(1e-12);
            m.normals[v] = nn.map(|x| (x / l) as f32);
        }
    }
}

fn mesh(g: &Geometry, name: &str, at: &M, by_id: &HashMap<i64, usize>, index_of: &HashMap<usize, usize>) -> RigMesh {
    let s = ZZZ_SCALE as f64;
    let mut skin: Vec<Vec<(u16, f32)>> = vec![Vec::new(); g.points.len()];
    for c in &g.clusters {
        let Some(&b) = by_id.get(&c.bone).and_then(|i| index_of.get(i)) else { continue };
        for (&i, &w) in c.indexes.iter().zip(&c.weights) {
            if w > 1e-5
                && let Some(v) = skin.get_mut(i as usize)
            {
                v.push((b as u16, w as f32));
            }
        }
    }
    for v in &mut skin {
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
    }
    let mut out = RigMesh { name: name.to_string(), at: *at, ..Default::default() };
    let mut seen: HashMap<(usize, [u32; 2], [u32; 3]), u32> = HashMap::new();
    let mut corner = 0usize;
    let mut point_of: Vec<usize> = Vec::new();
    for (pi, poly) in g.polys.iter().enumerate() {
        let slot = g.materials.get(pi).copied().unwrap_or(0).max(0) as u32;
        if out.subs.last().is_none_or(|s| s.0 != slot) {
            out.subs.push((slot, out.indices.len() as u32, 0));
        }
        let mut ids = Vec::with_capacity(poly.len());
        for &p in poly {
            let nrm = g.normals[corner];
            let col = g.colors.get(corner).map_or(crate::mesh::NEUTRAL_COLOR, |c| c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8));
            let uv = g.uvs[corner];
            corner += 1;
            let key = (p, [(uv[0] as f32).to_bits(), (uv[1] as f32).to_bits()], [(nrm[0] as f32).to_bits(), (nrm[1] as f32).to_bits(), (nrm[2] as f32).to_bits()]);
            let id = *seen.entry(key).or_insert_with(|| {
                let w = xform(at, g.points[p]);
                let nn = rotate(at, nrm);
                let l = len3(nn).max(1e-12);
                out.positions.push([(w[0] * s) as f32, (w[1] * s) as f32, (w[2] * s) as f32]);
                out.normals.push([(nn[0] / l) as f32, (nn[1] / l) as f32, (nn[2] / l) as f32]);
                // as the game's own vertex buffers have it (AnimeStudio already turned Unity's v round)
                out.uvs.push([uv[0] as f32, uv[1] as f32]);
                out.colors.push(col);
                out.skin.push(skin[p].clone());
                point_of.push(p);
                (out.positions.len() - 1) as u32
            });
            ids.push(id);
        }
        for k in 1..ids.len().saturating_sub(1) {
            out.indices.extend([ids[0], ids[k], ids[k + 1]]);
        }
        if let Some(s) = out.subs.last_mut() {
            s.2 = out.indices.len() as u32 - s.1;
        }
    }
    // a shape moves control points; every vertex made from a point moves with it
    let mut verts_of: Vec<Vec<u32>> = vec![Vec::new(); g.points.len()];
    for (v, &p) in point_of.iter().enumerate() {
        verts_of[p].push(v as u32);
    }
    for sh in &g.shapes {
        let mut moves: Vec<(u32, [f32; 3])> = Vec::new();
        for (&p, &d) in sh.indexes.iter().zip(&sh.deltas) {
            let w = rotate(at, d);
            if w.iter().all(|x| x.abs() < 1e-9) {
                continue;
            }
            for &v in verts_of.get(p).map(|v| v.as_slice()).unwrap_or(&[]) {
                moves.push((v, [(w[0] * s) as f32, (w[1] * s) as f32, (w[2] * s) as f32]));
            }
        }
        moves.sort_by_key(|m| m.0);
        out.shapes.push((sh.name.clone(), moves));
    }
    out
}

/// Reads a Unity text `.anim` (AnimeStudio's export of a clip) into a clip for `rig`'s bones.
pub fn load_anim(path: &Path, rig: &GameRig) -> Result<Clip, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    #[derive(PartialEq, Clone, Copy)]
    enum Sec {
        None,
        Rot,
        Pos,
        Scale,
        Float,
    }
    let mut sec = Sec::None;
    let mut name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut rate = 60.0f32;
    let mut stop = 0.0f32;
    let mut time = 0.0f32;
    let mut keys_t: Vec<f32> = Vec::new();
    let mut keys_v: Vec<[f32; 4]> = Vec::new();
    let mut tracks: HashMap<usize, Track> = HashMap::new();
    let mut morphs: Vec<MorphTrack> = Vec::new();
    let mut attribute = String::new();
    let num = |s: &str, k: &str| -> f32 {
        s.split(&format!("{k}: ")).nth(1).and_then(|r| r.split([',', '}']).next()).and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
    };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("  m_") {
            sec = match rest.split(':').next().unwrap_or("") {
                "RotationCurves" => Sec::Rot,
                "PositionCurves" => Sec::Pos,
                "ScaleCurves" => Sec::Scale,
                "FloatCurves" => Sec::Float,
                "Name" => {
                    name = rest.trim_start_matches("Name:").trim().to_string();
                    Sec::None
                }
                "SampleRate" => {
                    rate = rest.trim_start_matches("SampleRate:").trim().parse().unwrap_or(60.0);
                    Sec::None
                }
                _ => Sec::None,
            };
            continue;
        }
        let l = line.trim_start();
        if l.starts_with("m_StopTime:") {
            stop = l[11..].trim().parse().unwrap_or(0.0);
        }
        if sec == Sec::None {
            continue;
        }
        if let Some(t) = l.strip_prefix("time: ") {
            time = t.trim().parse().unwrap_or(0.0);
        } else if l.starts_with("value: {") {
            keys_t.push(time);
            keys_v.push([num(l, "x"), num(l, "y"), num(l, "z"), num(l, "w")]);
        } else if sec == Sec::Float && l.starts_with("value: ") {
            keys_t.push(time);
            keys_v.push([l[7..].trim().parse().unwrap_or(0.0), 0.0, 0.0, 0.0]);
        } else if let Some(a) = l.strip_prefix("attribute: ") {
            attribute = a.trim().to_string();
        } else if sec == Sec::Float && l.starts_with("path: ") {
            // blend shape weights (Unity's 0..100), keyed by crc32 of the shape's name
            let times = std::mem::take(&mut keys_t);
            let vals = std::mem::take(&mut keys_v);
            if let Some(h) = attribute.strip_prefix("blendShape.").and_then(|h| h.parse::<u32>().ok()) {
                morphs.push(MorphTrack { hash: h, keys: Keys { times, values: vals.iter().map(|v| v[0] / 100.0).collect() } });
            }
        } else if let Some(p) = l.strip_prefix("path: ") {
            let hash = p.trim().trim_start_matches("path_").parse::<u32>().ok().or_else(|| Some(crc32(p.trim())));
            let times = std::mem::take(&mut keys_t);
            let vals = std::mem::take(&mut keys_v);
            let Some(&b) = hash.and_then(|h| rig.paths.get(&h)) else { continue };
            let tr = tracks.entry(b).or_insert_with(|| Track { bone_hash: rig.bones[b].hash, ..Default::default() });
            let s = ZZZ_SCALE;
            match sec {
                Sec::Rot => tr.r = Keys { times, values: vals.iter().map(|v| [v[0], -v[1], -v[2], v[3]]).collect() },
                Sec::Pos => tr.t = Keys { times, values: vals.iter().map(|v| [-v[0] * s, v[1] * s, v[2] * s]).collect() },
                Sec::Scale => tr.s = Keys { times, values: vals.iter().map(|v| [v[0], v[1], v[2]]).collect() },
                Sec::None | Sec::Float => {}
            }
        }
    }
    let mut tracks: Vec<Track> = tracks.into_values().collect();
    tracks.sort_by_key(|t| t.bone_hash);
    morphs.sort_by_key(|m| m.hash);
    // face-only clips (expressions) move no bone
    if tracks.is_empty() && morphs.is_empty() {
        return Err(format!("{name}: nothing of the character moves in this clip"));
    }
    Ok(Clip { name: clip_label(&name), path: path.display().to_string(), duration: stop, fps: rate, interp: Interp::Linear, tracks, morphs })
}

/// "Avatar_Female_Size02_Belle_Ani_MainCity_Idle" -> "MainCity Idle".
pub fn clip_label(name: &str) -> String {
    let rest = name.split_once("_Ani_").map_or(name, |(_, r)| r);
    rest.split('_').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Where Huss keeps an agent's game rig: `<cache>/rigs/<Agent>/` with `model.fbx` and `anims/*.anim`.
/// A rig folder: `model.fbx` (the Animator: skeleton, and the meshes AnimeStudio could attach) and
/// `meshes\*.json` (mesh dumps, for the renderers it could not; any dump also replaces the FBX's mesh).
/// The weapon Animator's FBX in a rig folder (extract.rs): a copy of the agent's skeleton with the weapon's bones.
pub const WEAPON_FBX: &str = "weapon.fbx";

/// A 3ds Max Biped bone by its part ("head", "l upperarm"): "Bip001 Head" on most agents, Bip002 or Bip003 on some
/// newer ones (Lindverne, the Campus Lead). The first biped's when a rig has two.
fn biped(bones: &[Bone], part: &str) -> Option<usize> {
    bones.iter().position(|b| {
        let l = b.name.to_lowercase();
        l.strip_prefix("bip").and_then(|r| r.split_once(' ')).is_some_and(|(n, rest)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) && rest == part)
    })
}

/// Each node's path under its scene's top node ("Bone_Root/Bip001/..."), parents first.
fn node_paths(s: &fbx::Scene) -> (Option<i64>, Vec<(usize, String)>) {
    let root = s.models.iter().find(|m| m.parent.is_none() && m.kind != "Mesh").map(|m| m.id);
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut by_id: HashMap<i64, String> = HashMap::new();
    let mut frontier = vec![root];
    while let Some(p) = frontier.pop() {
        for (i, m) in s.models.iter().enumerate().filter(|(_, m)| m.parent == p && p.is_some()) {
            let path = match p.and_then(|p| by_id.get(&p)) {
                Some(pp) => format!("{pp}/{}", m.name),
                None => m.name.clone(),
            };
            by_id.insert(m.id, path.clone());
            out.push((i, path));
            frontier.push(Some(m.id));
        }
    }
    (root, out)
}

/// Adds the nodes of the weapon's scene the agent's lacks (the weapon's bones under the hands, its renderers under
/// the top), each under the agent's node with the same path as its parent; the shared skeleton stays the agent's.
fn graft(scene: &mut fbx::Scene, weapon: &fbx::Scene) {
    let (Some(root), mine) = node_paths(scene) else { return };
    let mut have: HashMap<String, i64> = mine.into_iter().map(|(i, p)| (p, scene.models[i].id)).collect();
    let (_, theirs) = node_paths(weapon);
    let mut next = scene.models.iter().map(|m| m.id).chain(scene.geometries.iter().map(|g| g.id)).min().unwrap_or(0).min(0) - 1_000_000;
    for (i, path) in theirs {
        if have.contains_key(&path) {
            continue;
        }
        let parent = match path.rsplit_once('/') {
            Some((pp, _)) => match have.get(pp) {
                Some(&id) => id,
                None => continue,
            },
            None => root,
        };
        let mut m = weapon.models[i].clone();
        m.id = next;
        next -= 1;
        m.parent = Some(parent);
        have.insert(path, m.id);
        scene.models.push(m);
    }
}

/// The rig in an extracted rig folder: the last one read is kept (a look switch reads it again), until its files
/// change.
pub fn load_dir(dir: &Path) -> Result<GameRig, String> {
    type Kept = Option<(String, GameRig)>;
    static LAST: std::sync::Mutex<Kept> = std::sync::Mutex::new(None);
    // the folder and the size and date of each file read
    let stamp = |p: &Path| std::fs::metadata(p).ok().map(|m| format!("{}:{}", m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())));
    let mut key = format!("{}|{:?}", dir.to_string_lossy(), stamp(&dir.join("model.fbx")));
    if let Ok(rd) = std::fs::read_dir(dir.join("meshes")) {
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files {
            key.push_str(&format!("|{}:{:?}", f.to_string_lossy(), stamp(&f)));
        }
    }
    if let Some((k, rig)) = LAST.lock().unwrap().as_ref()
        && *k == key
    {
        return Ok(rig.clone());
    }
    let rig = read_dir(dir)?;
    *LAST.lock().unwrap() = Some((key, rig.clone()));
    Ok(rig)
}

fn read_dir(dir: &Path) -> Result<GameRig, String> {
    let mut extra = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir.join("meshes")) {
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json"))).collect();
        files.sort();
        for f in files {
            let bytes = std::fs::read(&f).map_err(|e| format!("{}: {e}", f.display()))?;
            extra.push(read_mesh_json(&bytes)?);
        }
    }
    load_rig(&dir.join("model.fbx"), &extra)
}

pub fn rig_dir(agent: &str) -> PathBuf {
    crate::library::cache_dir().join("rigs").join(agent)
}

/// What a rig folder was read with (its `version.txt`): one read by an older Huss is read again.
/// 2: the meshes the game keeps apart (`SeparateMesh_...`), so most agents have their body to put a mod on.
pub const RIG_VERSION: &str = "2";

/// The agent's game rig, if one has been extracted by this Huss.
pub fn find(agent: &str) -> Option<PathBuf> {
    let d = rig_dir(agent);
    let current = std::fs::read_to_string(d.join("version.txt")).is_ok_and(|v| v.trim() == RIG_VERSION);
    // a rig pulled from a cutscene's copy of the Animator (no meshes came with it) is pulled again
    let empty = || std::fs::read_dir(d.join("meshes")).map_or(true, |mut r| r.next().is_none());
    let wrong = || crate::extract::entry(agent).is_some_and(|e| !e.meshes.is_empty()) && empty() && crate::extract::renderers_in(&d.join("model.fbx"), agent) == 0;
    (current && d.join("model.fbx").is_file() && !wrong()).then_some(d)
}

/// The clips next to a rig (sorted by name).
pub fn load_clips(dir: &Path, rig: &GameRig) -> (Vec<Clip>, Vec<String>) {
    let mut stems: Vec<PathBuf> = std::fs::read_dir(dir.join("anims"))
        .map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "anim" || x == "hclip")).map(|p| p.with_extension("")).collect())
        .unwrap_or_default();
    stems.sort();
    stems.dedup();
    let mut clips: Vec<Clip> = Vec::new();
    let mut warn = Vec::new();
    for stem in stems {
        let packed = stem.with_extension("hclip");
        let got = if packed.is_file() {
            std::fs::read(&packed).map_err(|e| e.to_string()).and_then(|b| huss_core::pack::unpack_clips(&b)).and_then(|mut v| v.pop().ok_or_else(|| "empty clip file".to_string()))
        } else {
            compact(&stem.with_extension("anim"), rig)
        };
        match got {
            Ok(mut c) => {
                // the game keeps some clips more than once (one per bundle): the first is enough
                if clips.iter().any(|o| o.name == c.name && (o.duration - c.duration).abs() < 1e-3) {
                    continue;
                }
                if clips.iter().any(|o| o.name == c.name) {
                    c.name = format!("{} ({})", c.name, clips.iter().filter(|o| o.name.starts_with(&c.name)).count() + 1);
                }
                clips.push(c)
            }
            Err(e) => warn.push(e),
        }
    }
    // (first: the rules after it measure the body where it stands)
    stand_in_place(&mut clips, rig);
    weapon_in_use(&mut clips, rig);
    put_down_weapons(&mut clips, rig);
    parked_out_of_sight(&mut clips, rig);
    let agent = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(p) = crate::replay::prefab::entry(&agent) {
        unstaged_out_of_sight(&mut clips, rig, &p.stage);
    }
    keep_resized_bones(&mut clips, rig);
    // the face expressions ("Facial" clips) hold the body in its rest pose: the game plays them over the
    // body's own clip, so here they keep only the head and what hangs on it, and take the idle for the rest
    let head = biped(&rig.bones, "head");
    let under_head = |mut b: usize| -> bool {
        loop {
            if Some(b) == head {
                return true;
            }
            match rig.bones[b].parent {
                p if p >= 0 => b = p as usize,
                _ => return false,
            }
        }
    };
    let head_hashes: std::collections::HashSet<u32> = (0..rig.bones.len()).filter(|&b| under_head(b)).map(|b| rig.bones[b].hash).collect();
    // the city idle: "MainCity Idle", else the first like it ("MainCity Idle01", "Maincity Stand Idle01"), else any idle
    let idle = {
        let l = |c: &Clip| c.name.to_lowercase();
        clips.iter().find(|c| l(c) == "maincity idle")
            .or_else(|| clips.iter().filter(|c| l(c).starts_with("maincity idle")).min_by_key(|c| c.name.to_lowercase()))
            .or_else(|| clips.iter().filter(|c| l(c).starts_with("maincity stand idle")).min_by_key(|c| c.name.to_lowercase()))
            .or_else(|| clips.iter().filter(|c| l(c).contains("idle") && !l(c).contains("facial")).min_by_key(|c| c.name.to_lowercase()))
            .cloned()
    };
    if let Some(idle) = idle {
        for c in clips.iter_mut().filter(|c| c.name.to_lowercase().contains("facial")) {
            c.tracks.retain(|t| head_hashes.contains(&t.bone_hash));
            for t in &idle.tracks {
                if !head_hashes.contains(&t.bone_hash) {
                    c.tracks.push(t.clone());
                }
            }
            c.duration = c.duration.max(idle.duration);
        }
    }
    // clips that never move her (helper and prop clips, the vent crawl where the game hides her) are left out
    let arms: Vec<&Bone> = ["l upperarm", "r upperarm", "l forearm", "r forearm", "spine"].iter().filter_map(|p| biped(&rig.bones, p)).map(|i| &rig.bones[i]).collect();
    // (no arm bones found: nothing to tell by, so every clip moves her)
    let still = |c: &Clip| {
        !arms.is_empty()
            && (0..=8).all(|f| {
            let t = c.duration * f as f32 / 8.0;
            arms.iter().all(|b| {
                c.track_of(b.hash).and_then(|k| c.sample(k, t).r).is_none_or(|q| (q[0] * b.r[0] + q[1] * b.r[1] + q[2] * b.r[2] + q[3] * b.r[3]).abs() > 0.9997)
            })
        })
    };
    let before = clips.len();
    // (and those that drive only a few helper bones)
    clips.retain(|c| !still(c) && (c.tracks.len() * 10 >= rig.bones.len() || !c.morphs.is_empty()));
    if clips.len() < before {
        warn.push(format!("{} clips left out: they never move the character", before - clips.len()));
    }
    clips.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    (clips, warn)
}

/// An outfit's skeleton can set a helper bone at another size and place than its agent's (Phoenix's costume shrinks
/// and moves her chest bones), and the outfit plays its agent's clips, keyed at the agent's size: such a key (scale
/// held near 1 where the outfit's rest scale is far from it) would throw the bone, and what hangs on it, off by the
/// difference. The outfit's own rest place and size are kept for it (its turns still play).
fn keep_resized_bones(clips: &mut [Clip], rig: &GameRig) {
    let off = |s: [f32; 3]| s.iter().any(|v| (v - 1.0).abs() > 0.1);
    let resized: HashMap<u32, [f32; 3]> = rig.bones.iter().filter(|b| off(b.s)).map(|b| (b.hash, b.s)).collect();
    if resized.is_empty() {
        return;
    }
    for c in clips.iter_mut() {
        for t in c.tracks.iter_mut() {
            let Some(rest) = resized.get(&t.bone_hash) else { continue };
            let unit = !t.s.is_empty() && t.s.values.iter().all(|v| v.iter().all(|x| (x - 1.0).abs() < 0.02));
            let far = |v: &[f32; 3]| v.iter().zip(rest).any(|(x, r)| (x / r - 1.0).abs() > 0.25);
            if unit && t.s.values.iter().all(far) {
                t.t = Keys::default();
                t.s = Keys::default();
            }
        }
    }
}

/// The weapon's bones ("Skn_R_Wpn_01", "Loc_LWpn_RHand", ...) sit beside the body in the bind pose: a clip that uses
/// the weapon (combat, the agent screen) keys them into the hands; one that does not (story, city) leaves them out or
/// parks them out of sight. So a clip that does not hold the weapon hides it, as the game does: its bones shrink to
/// nothing.
fn weapon_in_use(clips: &mut [Clip], rig: &GameRig) {
    let wpn = |b: &Bone| b.name.to_lowercase().contains("wpn");
    let weapon: std::collections::HashSet<u32> = rig.bones.iter().filter(|b| wpn(b)).map(|b| b.hash).collect();
    if weapon.is_empty() {
        return;
    }
    // the weapon bones hung on a body bone (everything else of the weapon hangs from these)
    let hung: Vec<u32> = rig.bones.iter().filter(|b| wpn(b) && b.parent >= 0 && !wpn(&rig.bones[b.parent as usize])).map(|b| b.hash).collect();
    // of those, the ones that carry a weapon: not the game's helpers ("Loc_"), and when some have weapon bones under
    // them (a sword's root), only those (a ribbon's loose bones reach far from the hand)
    let roots: Vec<u32> = hung.iter().copied().filter(|&h| rig.bones.iter().any(|b| b.hash == h && !b.name.to_lowercase().starts_with("loc"))).collect();
    let carries = |h: u32| rig.bones.iter().any(|b| b.parent >= 0 && rig.bones[b.parent as usize].hash == h && wpn(b));
    let roots: Vec<u32> = if roots.iter().any(|&h| carries(h)) { roots.into_iter().filter(|&h| carries(h)).collect() } else { roots };
    let holds = |c: &Clip| {
        !roots.is_empty() && roots.iter().all(|h| c.track_of(*h).and_then(|k| c.sample(k, 0.0).t).is_some_and(|t| len3(t.map(f64::from)) < 80.0))
    };
    let gone = |h: u32| Track { bone_hash: h, s: Keys { times: vec![0.0], values: vec![[1e-4; 3]] }, ..Default::default() };
    for c in clips.iter_mut() {
        if holds(c) {
            continue;
        }
        c.tracks.retain(|t| !weapon.contains(&t.bone_hash));
        c.tracks.extend(hung.iter().map(|&h| gone(h)));
        c.tracks.sort_by_key(|t| t.bone_hash);
    }
}

/// A clip that stands the agent somewhere in its own scene (the main menu's clips put agents metres off the origin,
/// across or up to 30 m high, where the game's menu set is) is moved back so the body stands where the rest pose has
/// it: Huss shows the agent alone, and its camera and pose tiles frame the origin. Measured in the clip's first
/// frame: when the pelvis stands farther from its rest place than its own rest height (about a metre), the highest
/// bones the clip carries that far (those whose parent stays near its rest place, or that have none) are moved back
/// (all keys) by the pelvis's offset across the floor, and up or down by what puts the lower foot where the rest pose
/// has it (a seated pose keeps its feet on the floor). Whatever hangs from those bones keeps its place beside the
/// body. Clips that stay near the origin are left as they are.
fn stand_in_place(clips: &mut [Clip], rig: &GameRig) {
    let Some(pelvis) = biped(&rig.bones, "pelvis") else { return };
    let feet: Vec<usize> = ["l foot", "r foot"].iter().filter_map(|f| biped(&rig.bones, f)).collect();
    let pos = |w: &[M], i: usize| [w[i][12], w[i][13], w[i][14]];
    let rest = frame_world(&Clip::default(), rig);
    let far = rest[pelvis][13].abs().max(1.0);
    let dist = |a: [f64; 3], b: [f64; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    let low = |w: &[M]| feet.iter().map(|&f| w[f][13]).fold(f64::INFINITY, f64::min);
    for c in clips.iter_mut() {
        let at = frame_world(c, rig);
        let carried = |i: usize| dist(pos(&at, i), pos(&rest, i)) > far;
        if !carried(pelvis) {
            continue;
        }
        let up = if feet.is_empty() { at[pelvis][13] - rest[pelvis][13] } else { low(&at) - low(&rest) };
        let d = [at[pelvis][12] - rest[pelvis][12], up, at[pelvis][14] - rest[pelvis][14]];
        for (i, b) in rig.bones.iter().enumerate() {
            let parent = usize::try_from(b.parent).ok();
            if !carried(i) || parent.is_some_and(carried) {
                continue;
            }
            // the move in the parent's frame, where the bone's keys are
            let l = match parent {
                Some(p) => {
                    let inv = inverse(&at[p]);
                    [0, 1, 2].map(|r| inv[r] * d[0] + inv[4 + r] * d[1] + inv[8 + r] * d[2])
                }
                None => d,
            };
            if let Some(t) = c.tracks.iter_mut().find(|t| t.bone_hash == b.hash) {
                for v in t.t.values.iter_mut() {
                    for k in 0..3 {
                        v[k] -= l[k] as f32;
                    }
                }
            }
        }
    }
}

/// A clip can carry a held weapon's branch away from the hand that holds it (the main menu's clips put a knife or a
/// spear down on the set, a metre or more from the agent): the game draws it there as a prop of its scene, which
/// Huss does not show, so floating beside the character it is out of place. A weapon branch runs from a weapon bone
/// (named for it: `wpn`, `weapon`) up through the prop helpers to the first body bone that holds it. While its top
/// stands farther from that body bone than a weapon is held (`HELD_REACH`), the branch shrinks onto the body bone:
/// for the whole clip when it is down from the first frame, else at the times it is down (sampled through the clip),
/// as a clip that does not hold the weapon hides it (`weapon_in_use`).
fn put_down_weapons(clips: &mut [Clip], rig: &GameRig) {
    let wpn = |b: &Bone| {
        let l = b.name.to_lowercase();
        l.contains("wpn") || l.contains("weapon")
    };
    let helper = |b: &Bone| wpn(b) || b.name.to_lowercase().contains("prop");
    // per weapon bone hung on a non-weapon bone: (the top of its branch under the holding body bone, that body bone)
    let mut branches: Vec<(usize, usize)> = Vec::new();
    for (i, b) in rig.bones.iter().enumerate() {
        if !wpn(b) || b.parent < 0 || wpn(&rig.bones[b.parent as usize]) {
            continue;
        }
        let mut top = i;
        let mut up = b.parent;
        while up >= 0 && helper(&rig.bones[up as usize]) {
            top = up as usize;
            up = rig.bones[up as usize].parent;
        }
        if up >= 0 && !branches.contains(&(top, up as usize)) {
            branches.push((top, up as usize));
        }
    }
    if branches.is_empty() {
        return;
    }
    let reach = |w: &[M], top: usize, holder: usize| (12..15).map(|k| (w[top][k] - w[holder][k]).powi(2)).sum::<f64>().sqrt();
    for c in clips.iter_mut() {
        let n = ((c.duration * 15.0).ceil() as usize).clamp(1, 240);
        let times: Vec<f32> = (0..=n).map(|i| c.duration * i as f32 / n as f32).collect();
        let worlds: Vec<Vec<M>> = times.iter().map(|&t| frame_world_at(c, rig, t)).collect();
        let mut changed = false;
        for &(top, holder) in &branches {
            let down: Vec<bool> = worlds.iter().map(|w| reach(w, top, holder) > HELD_REACH as f64).collect();
            if !down.iter().any(|&d| d) {
                continue;
            }
            let h = rig.bones[top].hash;
            let k = c.track_of(h);
            let mut g = Track { bone_hash: h, ..Default::default() };
            if down[0] && down.iter().all(|&d| d) {
                g.t = Keys { times: vec![0.0], values: vec![[0.0; 3]] };
                g.s = Keys { times: vec![0.0], values: vec![[1e-4; 3]] };
            } else {
                // keyed at each sample: as the clip has it while in the hand, on the hand and shrunk while down
                for (i, &t) in times.iter().enumerate() {
                    let at = k.map(|k| c.sample(k, t)).unwrap_or_default();
                    let (tv, sv) = if down[i] { ([0.0; 3], [1e-4; 3]) } else { (at.t.unwrap_or(rig.bones[top].t), at.s.unwrap_or(rig.bones[top].s)) };
                    g.t.times.push(t);
                    g.t.values.push(tv);
                    g.s.times.push(t);
                    g.s.values.push(sv);
                }
            }
            match k {
                Some(k) => {
                    c.tracks[k].t = g.t;
                    c.tracks[k].s = g.s;
                }
                None => c.tracks.push(g),
            }
            changed = true;
        }
        if changed {
            c.tracks.sort_by_key(|t| t.bone_hash);
        }
    }
}

/// Whether the rig's face mesh `name` goes in: the rig's faces stand in for the game's face draws (the shader that
/// takes the face's own maps), so one goes in only where the replay saw its renderer's main face draw let through
/// as the game's mesh. Not where the mod drew its own mesh there (its own face, eyes and all: the game's would lie
/// white under it) or skipped it (a mask or helmet in its place), nor for a face mesh the game draws as an ordinary
/// mesh (a mascot's head, a companion's face): that draw is kept as a part already, and a second copy would lie on
/// it. With nothing known (`None`: not the replay) every face goes in.
pub(crate) fn keeps_face(kept: Option<&std::collections::HashSet<String>>, name: &str) -> bool {
    kept.is_none_or(|k| k.iter().any(|n| n.eq_ignore_ascii_case(name)))
}

/// How far (units) from the hand a held weapon's branch can stand: past it, the clip has put the weapon down.
const HELD_REACH: f32 = 80.0;

/// How far under the floor (units) a clip puts what the game keeps out of sight there.
const PARKED_BELOW: f32 = 60.0;

/// How far from the pelvis (units, about 20 m) a clip puts what the game keeps out of sight away from the body.
const PARKED_AWAY: f32 = 1500.0;

/// Each bone's world position in a clip's first frame (the rest where the clip leaves a channel alone).
pub fn first_frame(c: &Clip, rig: &GameRig) -> Vec<[f64; 3]> {
    frame_world(c, rig).iter().map(|w| [w[12], w[13], w[14]]).collect()
}

/// Each bone's world matrix in a clip's first frame (the rest pose where the clip has no key).
fn frame_world(c: &Clip, rig: &GameRig) -> Vec<M> {
    frame_world_at(c, rig, 0.0)
}

/// (the same, by the name the staging rules use)
fn first_frame_world(c: &Clip, rig: &GameRig) -> Vec<M> {
    frame_world(c, rig)
}

/// Each bone's world matrix in a clip at `time` (seconds; the rest pose where the clip has no key).
fn frame_world_at(c: &Clip, rig: &GameRig, time: f32) -> Vec<M> {
    let mut world: Vec<M> = Vec::with_capacity(rig.bones.len());
    for b in &rig.bones {
        let s = c.track_of(b.hash).map(|k| c.sample(k, time)).unwrap_or_default();
        let (t, r, sc) = (s.t.unwrap_or(b.t), s.r.unwrap_or(b.r), s.s.unwrap_or(b.s));
        let local = trs(t.map(f64::from), &quat_mat(r.map(f64::from)), sc.map(f64::from));
        // (bones come parents first)
        let w = match usize::try_from(b.parent).ok().and_then(|p| world.get(p)) {
            Some(pw) => mul(pw, &local),
            None => local,
        };
        world.push(w);
    }
    world
}

/// What a clip parks under the floor, or far off from the body, is out of sight in the game (Seed's mech below the
/// city while she idles; a weapon a main menu clip sends hundreds of metres away): the top bone of each such branch
/// shrinks to nothing in that clip, as `weapon_in_use` hides a weapon, so it is not drawn beside the character nor
/// framed with her (it shrinks onto its parent bone).
fn parked_out_of_sight(clips: &mut [Clip], rig: &GameRig) {
    // shrunk onto its parent (which is above the floor), so nothing of it is left down there to frame
    let gone = |h: u32| Track { bone_hash: h, t: Keys { times: vec![0.0], values: vec![[0.0; 3]] }, s: Keys { times: vec![0.0], values: vec![[1e-4; 3]] }, ..Default::default() };
    let pelvis = biped(&rig.bones, "pelvis");
    for c in clips.iter_mut() {
        let at = first_frame(c, rig);
        let away = |b: usize| pelvis.is_some_and(|p| (0..3).map(|k| (at[b][k] - at[p][k]).powi(2)).sum::<f64>().sqrt() > PARKED_AWAY as f64);
        let under = |b: usize| (at[b][1] as f32) < -PARKED_BELOW || away(b);
        let tops: Vec<u32> = (0..rig.bones.len())
            .filter(|&b| under(b) && usize::try_from(rig.bones[b].parent).ok().is_none_or(|p| !under(p)))
            .map(|b| rig.bones[b].hash)
            .collect();
        if tops.is_empty() {
            continue;
        }
        for h in tops {
            match c.tracks.iter_mut().find(|t| t.bone_hash == h) {
                Some(t) => {
                    let g = gone(h);
                    t.t = g.t;
                    t.s = g.s;
                }
                None => c.tracks.push(gone(h)),
            }
        }
        c.tracks.sort_by_key(|t| t.bone_hash);
    }
}

/// A piece the agent screen brings out though its prefab keeps it off (`prefab::Prefab::stage`: Norma's mech seat,
/// Astra's staff) shows in a clip that brings it onto the body (her agent-screen and signal-search clips sit her on the
/// seat, put the staff in Astra's hand). A clip that leaves it away from the body (Norma's story and main-menu clips
/// leave the seat where the bind pose lays it out beside her; Astra's main-menu clip stands the staff a metre off,
/// half under the floor) does not stage it, so there it shrinks to nothing, as `parked_out_of_sight` hides what a
/// clip parks under the floor. The piece's branch: from each bone it skins on, up to the last parent that is not the
/// body (the biped's pelvis, what hangs under it, and the nodes above it). On the body: most of the piece, skinned on
/// the clip's first frame, lies in the box of the body's bones (grown by 15% of its height); the branch's own root
/// can stay on the floor under a seat she sits on.
fn unstaged_out_of_sight(clips: &mut [Clip], rig: &GameRig, stage: &[String]) {
    let Some(pelvis) = biped(&rig.bones, "pelvis") else { return };
    let n = rig.bones.len();
    // under the pelvis (bones come parents first), and the pelvis's own line up to the root
    let mut body = vec![false; n];
    body[pelvis] = true;
    for i in 0..n {
        if let Ok(p) = usize::try_from(rig.bones[i].parent) && p < i && body[p] {
            body[i] = true;
        }
    }
    let mut above = vec![false; n];
    let mut b = rig.bones[pelvis].parent;
    while let Ok(p) = usize::try_from(b) {
        above[p] = true;
        b = rig.bones[p].parent;
    }
    let mut tops: Vec<usize> = Vec::new();
    for m in rig.meshes.iter().filter(|m| stage.contains(&m.name)) {
        for (b, _) in m.skin.iter().flatten().filter(|(_, w)| *w > 0.0) {
            let mut t = *b as usize;
            if t >= n || body[t] || above[t] {
                continue;
            }
            while let Ok(p) = usize::try_from(rig.bones[t].parent) {
                if body[p] || above[p] {
                    break;
                }
                t = p;
            }
            if !tops.contains(&t) {
                tops.push(t);
            }
        }
    }
    if tops.is_empty() {
        return;
    }
    let gone = |h: u32| Track { bone_hash: h, s: Keys { times: vec![0.0], values: vec![[1e-4; 3]] }, ..Default::default() };
    let unbind: Vec<M> = first_frame_world(&Clip::default(), rig).iter().map(inverse).collect();
    let staged: Vec<&RigMesh> = rig.meshes.iter().filter(|m| stage.contains(&m.name)).collect();
    for c in clips.iter_mut() {
        let world = first_frame_world(c, rig);
        let at: Vec<[f64; 3]> = world.iter().map(|w| [w[12], w[13], w[14]]).collect();
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for i in (0..n).filter(|&i| body[i]) {
            for k in 0..3 {
                lo[k] = lo[k].min(at[i][k]);
                hi[k] = hi[k].max(at[i][k]);
            }
        }
        let g = 0.15 * (hi[1] - lo[1]).max(0.0);
        let (mut inside, mut all) = (0usize, 0usize);
        for m in &staged {
            for (v, s) in m.skin.iter().enumerate().step_by(8) {
                let p = m.positions[v].map(f64::from);
                let mut q = [0.0; 3];
                for &(b, w) in s.iter().filter(|(b, _)| (*b as usize) < n) {
                    let k = mul(&world[b as usize], &unbind[b as usize]);
                    for (r, x) in xform(&k, p).into_iter().enumerate() {
                        q[r] += w as f64 * x;
                    }
                }
                all += 1;
                inside += (0..3).all(|k| q[k] >= lo[k] - g && q[k] <= hi[k] + g) as usize;
            }
        }
        let on_body = inside * 2 >= all.max(1);
        if on_body {
            continue;
        }
        for &t in &tops {
            let h = rig.bones[t].hash;
            match c.tracks.iter_mut().find(|x| x.bone_hash == h) {
                Some(x) => x.s = gone(h).s,
                None => c.tracks.push(gone(h)),
            }
        }
        c.tracks.sort_by_key(|t| t.bone_hash);
    }
}

/// The clips Huss shows: the combat idle (weapon in hand) and the AFK idle (each from the agent's own clip or, for
/// rigs read with fewer clips, the city one), then the story poses and the agent-screen and signal-search poses. With none found the list stays as it was.
/// The poses Huss shows for an agent, in order: a name, and the game's clips (by `clip_label`, lower-case) that
/// can be it.
const SET: &[(&str, &[&str])] = &[
        ("Idle", &["idle loop", "idle", "maincity idle", "maincity idle loop", "mc idle loop", "maincity idle01", "maincity stand idle", "maincity stand idle01", "mc stand idle01 loop"]),
        ("Idle (AFK)", &["idle afk"]),
        // the story (dialogue) poses
        ("Happy", &["gal happy loop", "galgame happy loop"]),
        ("Shy", &["gal shy loop", "galgame shy loop"]),
        ("Surprised", &["gal surprise loop", "galgame surprise loop"]),
        ("Thinking", &["gal think loop", "galgame think loop"]),
        ("Special", &["gal special loop", "galgame special loop"]),
        ("Special 2", &["gal special02 loop", "galgame special02 loop"]),
        // the agent screens and the signal search
        ("Agent select", &["ui charsel loop"]),
        ("Agent details", &["ui detail"]),
        ("Main menu", &["ui mainpage 01"]),
        ("Signal search", &["gacha loop"]),
        ("Signal search 2", &["gacha loop 02"]),
];

/// Whether a game clip (its full name) is one of the poses Huss shows: only those are read from the game.
pub fn wanted_clip(name: &str) -> bool {
    let l = clip_label(name).to_lowercase();
    SET.iter().any(|(_, names)| names.contains(&l.as_str()))
}

pub fn main_set(clips: Vec<Clip>) -> Vec<Clip> {
    let picked: Vec<Clip> = SET
        .iter()
        .filter_map(|(label, names)| {
            let c = names.iter().find_map(|n| clips.iter().find(|c| c.name.to_lowercase() == *n))?;
            let mut c = c.clone();
            c.name = label.to_string();
            Some(c)
        })
        .collect();
    if picked.is_empty() { clips } else { picked }
}

/// Reads a Unity `.anim` and keeps it as a small `.hclip` beside it (Unity's text is huge: Belle's idle is
/// 65 MB), with the keys a straight line between their neighbours already gives left out.
pub fn compact(path: &Path, rig: &GameRig) -> Result<Clip, String> {
    let mut c = load_anim(path, rig)?;
    reduce(&mut c);
    let _ = std::fs::write(path.with_extension("hclip"), huss_core::pack::pack_clips(std::slice::from_ref(&c)));
    Ok(c)
}

/// Drops keys that a straight line between the keys kept around them gives to within `eps`.
fn thin<T: Copy>(k: &mut Keys<T>, eps: f32, lerp: impl Fn(&T, &T, f32) -> T, dist: impl Fn(&T, &T) -> f32) {
    let n = k.times.len();
    if n < 3 {
        return;
    }
    let (mut t, mut v) = (vec![k.times[0]], vec![k.values[0]]);
    let mut last = 0;
    for i in 1..n - 1 {
        // can the line from the last kept key to the next one still stand in for every key since?
        let (t0, v0) = (k.times[last], k.values[last]);
        let span = k.times[i + 1] - t0;
        let fits = (last + 1..=i).all(|j| {
            let a = if span > 1e-9 { (k.times[j] - t0) / span } else { 0.0 };
            dist(&lerp(&v0, &k.values[i + 1], a), &k.values[j]) <= eps
        });
        if !fits {
            t.push(k.times[i]);
            v.push(k.values[i]);
            last = i;
        }
    }
    t.push(k.times[n - 1]);
    v.push(k.values[n - 1]);
    // a channel that never changes needs one key
    if v.len() == 2 && dist(&v[0], &v[1]) <= eps {
        t.pop();
        v.pop();
    }
    k.times = t;
    k.values = v;
}

fn reduce(c: &mut Clip) {
    let l3 = |a: &[f32; 3], b: &[f32; 3], t: f32| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
    let d3 = |a: &[f32; 3], b: &[f32; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max);
    let l4 = |a: &[f32; 4], b: &[f32; 4], t: f32| {
        let s = if (0..4).map(|i| a[i] * b[i]).sum::<f32>() < 0.0 { -1.0 } else { 1.0 };
        let q: [f32; 4] = std::array::from_fn(|i| a[i] + (b[i] * s - a[i]) * t);
        let l = q.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
        q.map(|x| x / l)
    };
    let d4 = |a: &[f32; 4], b: &[f32; 4]| 1.0 - (0..4).map(|i| a[i] * b[i]).sum::<f32>().abs();
    for tr in &mut c.tracks {
        thin(&mut tr.t, 0.002, l3, d3);
        thin(&mut tr.r, 2e-8, l4, d4);
        thin(&mut tr.s, 1e-4, l3, d3);
    }
    for m in &mut c.morphs {
        thin(&mut m.keys, 1e-3, |a, b, t| a + (b - a) * t, |a, b| (a - b).abs());
    }
}

/// A lookup of the game's skinned vertices by position (the face left out: mods never draw it).
struct Grid<'a> {
    rig: &'a GameRig,
    cells: HashMap<(i32, i32, i32), Vec<(usize, usize)>>,
}

const CELL: f32 = 2.0;

/// How much nearer the camera the brows and lashes are drawn over the fringe: enough to clear it (about 4 cm).
const EYES_FRONT: f32 = 3.0;
/// How far (units) an eye shape must move a face vertex for it to count as part of the eye.
const EYE_MOVE: f32 = 0.02;
/// Highlights sit a hair in front of the iris they light.
const HIGHLIGHT_FRONT: f32 = 0.1;

/// The game face's layers, as the game draws them (one mesh here, several materials in game):
/// skin, eye whites (the masks the irises show through), irises (on the eye bones, the biggest piece
/// on each), highlights (the other pieces on the eye bones, added), the eyelid shadow (a light piece the
/// eye shapes move, multiplied), and the brows and lashes (atlas top-left strip) again over the fringe.
/// Returns (label, triangle indices, role, front).
fn face_layers(m: &RigMesh, bones: &[Bone], tex: Option<&huss_core::model::Image>) -> Vec<(&'static str, Vec<u32>, huss_core::model::Role, f32)> {
    use huss_core::model::Role;
    let n = m.positions.len();
    // pieces: vertices joined by triangles and by sharing a position (uv seams split them)
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let join = |p: &mut Vec<usize>, a: usize, b: usize| {
        let (ra, rb) = (root(p, a), root(p, b));
        p[ra] = rb;
    };
    let mut at: HashMap<[u32; 3], usize> = HashMap::new();
    for v in 0..n {
        let k = m.positions[v].map(|x| (x * 1000.0).round().to_bits());
        match at.get(&k) {
            Some(&o) => join(&mut parent, v, o),
            None => {
                at.insert(k, v);
            }
        }
    }
    for t in m.indices.chunks_exact(3) {
        join(&mut parent, t[0] as usize, t[1] as usize);
        join(&mut parent, t[1] as usize, t[2] as usize);
    }
    let piece: Vec<usize> = (0..n).map(|v| root(&mut parent, v)).collect();
    let mut size: HashMap<usize, usize> = HashMap::new();
    for t in m.indices.chunks_exact(3) {
        *size.entry(piece[t[0] as usize]).or_default() += 1;
    }
    let main = size.iter().max_by_key(|e| *e.1).map(|e| *e.0).unwrap_or(0);

    // what the eye shapes move, and which vertices hang on an eye bone
    let mut eye_moved = vec![false; n];
    for (name, moves) in &m.shapes {
        if name.starts_with("Fac_Eye") {
            for &(v, d) in moves {
                if d.iter().map(|x| x * x).sum::<f32>() > EYE_MOVE * EYE_MOVE {
                    eye_moved[v as usize] = true;
                }
            }
        }
    }
    let eye_bone = |v: usize| -> Option<u16> {
        m.skin[v].first().filter(|s| s.1 > 0.5 && bones[s.0 as usize].name.to_lowercase().ends_with("_eye")).map(|s| s.0)
    };
    // the biggest piece on each eye bone is its iris
    let mut on_bone: HashMap<u16, HashMap<usize, usize>> = HashMap::new();
    for t in m.indices.chunks_exact(3) {
        if let Some(bone) = eye_bone(t[0] as usize) {
            *on_bone.entry(bone).or_default().entry(piece[t[0] as usize]).or_default() += 1;
        }
    }
    let irises: Vec<usize> = on_bone.values().filter_map(|p| p.iter().max_by_key(|e| *e.1).map(|e| *e.0)).collect();

    let texel_at = |uv: [f32; 2]| -> [f32; 4] {
        let Some(img) = tex.filter(|i| i.width > 0 && i.height > 0) else { return [0.5; 4] };
        let x = ((uv[0].rem_euclid(1.0) * img.width as f32) as u32).min(img.width - 1);
        let y = ((uv[1].rem_euclid(1.0) * img.height as f32) as u32).min(img.height - 1);
        let o = ((y * img.width + x) * 4) as usize;
        std::array::from_fn(|k| img.rgba.get(o + k).copied().unwrap_or(0) as f32 / 255.0)
    };
    let texel = |t: &[u32]| texel_at(t.iter().fold([0f32; 2], |a, &i| [a[0] + m.uvs[i as usize][0] / 3.0, a[1] + m.uvs[i as usize][1] / 3.0]));
    // each eye white is a fan of triangles round one white point the eye shapes move: every triangle
    // on that point is eye white, shaded edge or not
    let mut degree = vec![0usize; n];
    for t in m.indices.chunks_exact(3) {
        for &i in t {
            degree[i as usize] += 1;
        }
    }
    let hub: Vec<bool> = (0..n)
        .map(|v| piece[v] == main && eye_moved[v] && degree[v] >= 8 && { let c = texel_at(m.uvs[v]); c[0].min(c[1]).min(c[2]) > 0.86 })
        .collect();
    // then out from the fan over the rest of the eye white: painted white or grey (shaded under the lid),
    // never skin coloured
    let tris: Vec<&[u32]> = m.indices.chunks_exact(3).collect();
    let neutral = |c: [f32; 4]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]) < 0.08 && c[0].min(c[1]).min(c[2]) > 0.45;
    let centre = |t: &[u32]| -> [f32; 3] { t.iter().fold([0f32; 3], |a, &i| { let p = m.positions[i as usize]; [a[0] + p[0] / 3.0, a[1] + p[1] / 3.0, a[2] + p[2] / 3.0] }) };
    let marks = marked(m);
    let (mut is_white, grow): (Vec<bool>, Vec<bool>) = if marks {
        // with the game's marks: the eye white is the light, uncoloured skin in front of an iris (each eye's
        // iris, from the marks: green under 16, red 255), grown over the white skin joined to it near that eye
        let skin = |t: &[u32]| { let c = m.colors[t[0] as usize]; c[1] == 255 && (16..64).contains(&c[2]) };
        let mut boxes: Vec<[f32; 5]> = Vec::new(); // x0 x1 y0 y1 z0, one per side
        for side in [-1f32, 1.0] {
            let mut b = [f32::MAX, f32::MIN, f32::MAX, f32::MIN, f32::MAX];
            for t in tris.iter().filter(|t| { let c = m.colors[t[0] as usize]; c[1] < 16 && c[0] == 255 }) {
                for &i in t.iter() {
                    let p = m.positions[i as usize];
                    if p[0] * side > 0.0 {
                        b = [b[0].min(p[0]), b[1].max(p[0]), b[2].min(p[1]), b[3].max(p[1]), b[4].min(p[2])];
                    }
                }
            }
            if b[0] < b[1] {
                boxes.push(b);
            }
        }
        let near = |p: [f32; 3], wide: f32| boxes.iter().any(|b| {
            let (cx, w) = ((b[0] + b[1]) / 2.0, (b[1] - b[0]) / 2.0 * wide);
            (p[0] - cx).abs() < w && p[1] > b[2] - (b[3] - b[2]) * 0.2 && p[1] < b[3] + (b[3] - b[2]) * 0.2 && p[2] > b[4]
        });
        (
            tris.iter().map(|t| skin(t) && near(centre(t), 1.0) && neutral(texel(t))).collect(),
            tris.iter().map(|t| skin(t) && near(centre(t), 2.0) && neutral(texel(t))).collect(),
        )
    } else {
        (tris.iter().map(|t| t.iter().any(|&i| hub[i as usize])).collect(), tris.iter().map(|t| piece[t[0] as usize] == main && neutral(texel(t))).collect())
    };
    loop {
        let mut in_white = vec![false; n];
        for (k, t) in tris.iter().enumerate() {
            if is_white[k] {
                for &i in t.iter() {
                    in_white[i as usize] = true;
                }
            }
        }
        let mut more = false;
        for (k, t) in tris.iter().enumerate() {
            if !is_white[k] && grow[k] && t.iter().any(|&i| in_white[i as usize]) {
                is_white[k] = true;
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    // a piece's mean brightness, for telling the light eyelid shadow from the dark lashes
    let mut light: HashMap<usize, (f32, usize)> = HashMap::new();
    let mut alpha: HashMap<usize, (f32, usize)> = HashMap::new();
    for t in m.indices.chunks_exact(3) {
        let c = texel(t);
        let e = light.entry(piece[t[0] as usize]).or_default();
        e.0 += (c[0] + c[1] + c[2]) / 3.0;
        e.1 += 1;
        let e = alpha.entry(piece[t[0] as usize]).or_default();
        e.0 += c[3];
        e.1 += 1;
    }

    let (mut skin, mut white, mut eyes, mut high, mut shade, mut through, mut lid_shade) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut layers = Vec::new();
    if marked(m) {
        // the game marks its face in the vertex colours: green under 16 is the eye material (red 255 the
        // irises, any other red a row of its eye colour table), green 255 with blue under 16 the brows and
        // lashes, the rest skin, mouth and teeth (the same on every agent)
        for (k, t) in m.indices.chunks_exact(3).enumerate() {
            let c = m.colors[t[0] as usize];
            if c[1] < 16 {
                if c[0] == 255 { eyes.extend_from_slice(t) } else { layers.extend_from_slice(t) }
            } else if c[2] < 16 {
                through.extend_from_slice(t);
                skin.extend_from_slice(t)
            } else if is_white[k] {
                white.extend_from_slice(t)
            } else {
                skin.extend_from_slice(t)
            }
        }
        let eye_role = if white.is_empty() { Role::Normal } else { Role::Eye };
        return vec![
            ("Face", skin, Role::Normal, 0.0),
            ("Eye whites", white, Role::EyeWhite, 0.0),
            ("Irises", eyes, eye_role, 0.0),
            ("Eye layers", layers, Role::EyeLayer, HIGHLIGHT_FRONT),
            ("Brows through hair", through, Role::SeeThrough, EYES_FRONT),
        ];
    }
    for (k, t) in m.indices.chunks_exact(3).enumerate() {
        let (v0, pc) = (t[0] as usize, piece[t[0] as usize]);
        let moved = t.iter().any(|&i| eye_moved[i as usize]);
        if pc == main {
            // the band of pure white over the top of the eye is the lid's shadow (the game colours it from a
            // table); the eye white itself is painted a warm off-white
            let c = texel(t);
            if is_white[k] {
                white.extend_from_slice(t)
            } else if moved && c[0].min(c[1]).min(c[2]) > 0.97 {
                lid_shade.extend_from_slice(t)
            } else {
                skin.extend_from_slice(t)
            }
        } else if eye_bone(v0).is_some() {
            // see-through pieces are the lid's shadow on the eye; solid ones are highlights
            if irises.contains(&pc) {
                eyes.extend_from_slice(t)
            } else if alpha.get(&pc).is_some_and(|a| a.0 / (a.1 as f32) < 0.9) {
                lid_shade.extend_from_slice(t)
            } else {
                high.extend_from_slice(t)
            }
        } else if moved && light.get(&pc).is_some_and(|l| l.0 / l.1 as f32 > 0.45) {
            shade.extend_from_slice(t)
        } else {
            let uv = t.iter().fold([0f32; 2], |a, &i| [a[0] + m.uvs[i as usize][0] / 3.0, a[1] + m.uvs[i as usize][1] / 3.0]);
            if uv[1] < 0.205 && uv[0] < 0.40 {
                through.extend_from_slice(t);
            }
            skin.extend_from_slice(t)
        }
    }
    // without eye whites to show through, the irises draw as plain parts
    let eye_role = if white.is_empty() { Role::Normal } else { Role::Eye };
    vec![
        ("Face", skin, Role::Normal, 0.0),
        ("Eye whites", white, Role::EyeWhite, 0.0),
        ("Irises", eyes, eye_role, 0.0),
        ("Eye highlights", high, Role::Highlight, HIGHLIGHT_FRONT),
        ("Eyelid shadow", shade, Role::Multiply, 0.0),
        ("Eye shadow", lid_shade, Role::EyeShadow, HIGHLIGHT_FRONT),
        ("Brows through hair", through, Role::SeeThrough, EYES_FRONT),
    ]
}

/// The game's eye colour table (the first row of its shared Eye_E texture, which every agent's eye material
/// reads): RGBA by the eye layer's vertex red. 0 a faint teal, 1 and 2 the lid's dark shadow, 3 grey, 4 white.
const EYE_TABLE: [[u8; 4]; 4] = [[89, 128, 125, 51], [26, 24, 22, 153], [26, 24, 22, 102], [153, 153, 153, 255]];

fn eye_table(red: u8) -> [u8; 4] {
    EYE_TABLE.get(red as usize).copied().unwrap_or([255; 4])
}

/// Whether the face carries the game's vertex colour marks (its eye material's vertices have green under 16).
fn marked(m: &RigMesh) -> bool {
    m.indices.chunks_exact(3).any(|t| m.colors.get(t[0] as usize).is_some_and(|c| c[1] < 16))
}

fn cell(p: [f32; 3]) -> (i32, i32, i32) {
    ((p[0] / CELL).floor() as i32, (p[1] / CELL).floor() as i32, (p[2] / CELL).floor() as i32)
}

fn is_face(name: &str) -> bool {
    let l = name.to_lowercase();
    l.contains("face") || l.contains("shadow")
}

impl<'a> Grid<'a> {
    fn new(rig: &'a GameRig) -> Self {
        let mut cells: HashMap<(i32, i32, i32), Vec<(usize, usize)>> = HashMap::new();
        for (mi, m) in rig.meshes.iter().enumerate() {
            if is_face(&m.name) {
                continue;
            }
            for (vi, p) in m.positions.iter().enumerate() {
                if !m.skin[vi].is_empty() {
                    cells.entry(cell(*p)).or_default().push((mi, vi));
                }
            }
        }
        Grid { rig, cells }
    }

    /// The skin of the nearest game vertex (searching outwards up to ~16 units).
    fn nearest(&self, p: [f32; 3]) -> Option<&'a [(u16, f32)]> {
        self.nearest_at(p).map(|x| x.1)
    }

    /// How far the nearest game vertex is, and its skin.
    fn nearest_at(&self, p: [f32; 3]) -> Option<(f32, &'a [(u16, f32)])> {
        let (cx, cy, cz) = cell(p);
        let mut best: Option<(f32, usize, usize)> = None;
        for r in 1..=8i32 {
            for dx in -r..=r {
                for dy in -r..=r {
                    for dz in -r..=r {
                        if dx.abs().max(dy.abs()).max(dz.abs()) != r && r > 1 {
                            continue;
                        }
                        for &(mi, vi) in self.cells.get(&(cx + dx, cy + dy, cz + dz)).map(|v| v.as_slice()).unwrap_or(&[]) {
                            let q = self.rig.meshes[mi].positions[vi];
                            let d = (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) + (q[2] - p[2]).powi(2);
                            if best.is_none_or(|b| d < b.0) {
                                best = Some((d, mi, vi));
                            }
                        }
                    }
                }
            }
            if best.is_some_and(|b| b.0.sqrt() <= (r - 1) as f32 * CELL) || (best.is_some() && r >= 2) {
                break;
            }
        }
        best.map(|(d, mi, vi)| (d.sqrt(), self.rig.meshes[mi].skin[vi].as_slice()))
    }
}

/// The mod's vertex groups that are not on this character: a model the game draws apart from it (a skill's effect
/// such as Dialyn's portal legs, a companion such as Seed's mech), in its own space. Such a group lies wholly off the
/// character's box (with a margin of a third of its height), or is far bigger than the character with next to none
/// of it on the character's mesh. Wings, tails and props that reach out from the character are neither.
fn stray_groups(rig: &GameRig, grid: &Grid, positions: &[[f32; 3]], group: &[u32]) -> Vec<u32> {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for m in rig.meshes.iter().filter(|m| !is_face(&m.name)) {
        for p in &m.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    if lo[0] > hi[0] {
        return Vec::new();
    }
    let diag = |lo: &[f32; 3], hi: &[f32; 3]| ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
    let size = diag(&lo, &hi);
    let margin = (hi[1] - lo[1]) / 3.0;
    let mut groups: HashMap<u32, Vec<usize>> = HashMap::new();
    for (v, &g) in group.iter().enumerate().take(positions.len()) {
        groups.entry(g).or_default().push(v);
    }
    let mut out = Vec::new();
    for (g, vs) in groups {
        let (mut glo, mut ghi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &v in &vs {
            for k in 0..3 {
                glo[k] = glo[k].min(positions[v][k]);
                ghi[k] = ghi[k].max(positions[v][k]);
            }
        }
        let apart = (0..3).any(|k| glo[k] > hi[k] + margin || ghi[k] < lo[k] - margin);
        let step = (vs.len() / 300).max(1);
        let picked: Vec<usize> = vs.iter().copied().step_by(step).collect();
        let on = picked.iter().filter(|&&v| grid.nearest_at(positions[v]).is_some_and(|x| x.0 <= 4.0 * CELL)).count() as f32 / picked.len().max(1) as f32;
        let huge = diag(&glo, &ghi) > 3.0 * size && on < 0.1;
        // nowhere on the body and reaching well under the floor: a prop the game hangs on bones of its own (a
        // hoverboard kept under the ground in its bind pose), not something the character wears
        let sunk = on < 0.05 && glo[1] < lo[1] - margin;
        if std::env::var("HUSS_ZZZ_DIAG").is_ok() {
            eprintln!("HUSSSTRAY part={g} size={:.0} of {size:.0} on={on:.2} apart={apart} huge={huge} sunk={sunk}", diag(&glo, &ghi));
        }
        if apart || huge || sunk {
            out.push(g);
        }
    }
    out
}

/// The game draws a part without skinning (no Blend buffer: a halo, a hairpin) whole on one node: such a part, when
/// it is small beside the character, goes whole on the bone that most of the game vertices it lies on hang from,
/// rather than each vertex on its nearest one's (which tears it between bones as they move).
fn rigid_groups(rig: &GameRig, positions: &[[f32; 3]], group: &[u32], blend: &[Option<crate::mesh::Blend>], near: &[Option<&[(u16, f32)]>]) -> HashMap<u32, u16> {
    let (lo, hi) = rig.meshes.iter().filter(|m| !is_face(&m.name)).flat_map(|m| m.positions.iter()).fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p[1]), a.1.max(p[1])));
    let height = hi - lo;
    let mut parts: HashMap<u32, (bool, [f32; 3], [f32; 3], HashMap<u16, f32>)> = HashMap::new();
    for v in 0..positions.len().min(group.len()).min(blend.len()).min(near.len()) {
        let e = parts.entry(group[v]).or_insert((true, [f32::MAX; 3], [f32::MIN; 3], HashMap::new()));
        e.0 &= blend[v].is_none();
        for k in 0..3 {
            e.1[k] = e.1[k].min(positions[v][k]);
            e.2[k] = e.2[k].max(positions[v][k]);
        }
        for &(bone, w) in near[v].unwrap_or(&[]) {
            *e.3.entry(bone).or_default() += w;
        }
    }
    parts
        .into_iter()
        .filter(|(_, (none, lo, hi, _))| *none && height > 0.0 && ((0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f32>()).sqrt() < height / 2.0)
        .filter_map(|(g, (_, _, _, w))| w.into_iter().max_by(|a, c| a.1.total_cmp(&c.1)).map(|(bone, _)| (g, bone)))
        .collect()
}

/// Each (part, slot) of the mod's skinning to a bone of the rig. A part's slots are places in the bone list of the
/// game renderer it replaces (the game skins every renderer with its own list): when the votes (each slot's bones
/// from the game vertices its vertices lie on) agree with one renderer's list for most of a part's weight, that
/// renderer is the one, and its list says every slot's bone, those its vertices vote for wrongly (a slot whose
/// vertices sit nearer another bone's: a made-over body) or not at all (geometry of the mod's own) included.
/// Otherwise, and for slots past the list or on a bone this rig lacks, the vote stands.
/// Also returns, for each part whose renderer was found, that renderer (an index into the rig's meshes).
fn slot_bones(rig: &GameRig, votes: &HashMap<(u32, u32), HashMap<u16, f32>>, group: &[u32], blend: &[Option<crate::mesh::Blend>]) -> (HashMap<(u32, u32), u16>, HashMap<u32, usize>) {
    let mut renderers: HashMap<u32, usize> = HashMap::new();
    let mut map: HashMap<(u32, u32), u16> = votes.iter().filter_map(|(k, m)| m.iter().max_by(|a, c| a.1.total_cmp(c.1)).map(|(&bone, _)| (*k, bone))).collect();
    // each part's slots in use, and how many vertices weigh on each
    let mut used: HashMap<u32, HashMap<u32, usize>> = HashMap::new();
    for (v, bl) in blend.iter().enumerate() {
        let Some((idx, w)) = bl else { continue };
        for k in 0..4 {
            if w[k] > 1e-4 {
                *used.entry(group[v]).or_default().entry(idx[k]).or_default() += 1;
            }
        }
    }
    let diag = std::env::var("HUSS_ZZZ_DIAG").is_ok();
    for (&g, slots) in &used {
        // a slot's weight in the vote: how much its vertices voted; a renderer's list agrees on it when the bone it
        // names there got at least half the votes of the slot's favourite (a vertex between two bones votes both)
        let mass = |s: u32| votes.get(&(g, s)).map_or(0.0, |m| m.values().sum::<f32>());
        let total: f32 = slots.keys().map(|&s| mass(s)).sum();
        if total <= 0.0 {
            continue;
        }
        let top = slots.keys().copied().max().unwrap_or(0) as usize;
        let score = |m: &RigMesh| -> f32 {
            slots
                .keys()
                .filter(|&&s| {
                    let Some(v) = votes.get(&(g, s)) else { return false };
                    let best = v.values().copied().fold(0.0, f32::max);
                    m.palette.get(s as usize).and_then(|b| v.get(b)).is_some_and(|&x| x >= best * 0.5)
                })
                .map(|&s| mass(s))
                .sum::<f32>()
                / total
        };
        let best = rig.meshes.iter().enumerate().filter(|(_, m)| m.palette.len() > top).map(|(i, m)| ((i, m), score(m))).max_by(|a, c| a.1.total_cmp(&c.1));
        if diag {
            eprintln!("HUSSPAL part={g} slots={} renderer={:?}", slots.len(), best.map(|((_, m), s)| format!("{} {s:.2}", m.name)));
        }
        let Some(((mi, m), _)) = best.filter(|b| b.1 >= 0.6) else { continue };
        renderers.insert(g, mi);
        for &slot in slots.keys() {
            if let Some(&bone) = m.palette.get(slot as usize).filter(|&&b| (b as usize) < rig.bones.len()) {
                map.insert((g, slot), bone);
            }
        }
    }
    (map, renderers)
}

/// Where each renderer stands against the one most of the rig's renderers share (the body's), when that differs:
/// the transform (column-major, metres) from what its own draw holds (the replay's skin pass runs in the bind pose, so
/// a draw holds its mesh as the renderer has it, as a mod's buffer for it does) to the rig. The game skins a renderer
/// with its own bone list and its bind poses, which carry where it stands: a weapon or prop renderer placed off the
/// root (Piper's saw 73 cm beside her, Hugo's scythe a metre off, Yuzuha's umbrella overhead) is drawn there, and its
/// bones put it in the hand. Renderers standing where the body does, with bind poses that agree with the rig: None.
pub(crate) fn placements(rig: &GameRig) -> Vec<Option<M>> {
    let Some(common) = common_at(rig) else { return Vec::new() };
    let back = inverse(&common);
    rig.meshes
        .iter()
        .map(|m| {
            let p = mul(&m.at, &back);
            let off = (0..16).any(|i| (p[i] - ident()[i]).abs() > 1e-4) || m.slots.iter().flatten().any(|q| (0..16).any(|i| (q[i] - m.at[i]).abs() > 1e-3));
            off.then_some(p)
        })
        .collect()
}

/// Where most of the rig's renderers stand (by vertices: the body's place, however many small pieces stand elsewhere).
fn common_at(rig: &GameRig) -> Option<M> {
    let key = |m: &M| m.map(|x| (x * 1000.0).round() as i64);
    let mut counts: HashMap<[i64; 16], (usize, M)> = HashMap::new();
    for m in &rig.meshes {
        counts.entry(key(&m.at)).or_insert((0, m.at)).0 += m.positions.len().max(1);
    }
    counts.values().max_by_key(|c| c.0).map(|c| c.1)
}

/// The groups whose blend indices are read in the bone list of the renderer the replay saw draw them (`drawn`): those
/// moved to where that renderer stands (`placed`) that the votes found no list for (`voted`; a mod's own weapon does
/// not lie on the game's). A group with a slot past the list, or on a bone the rig lacks, keeps its votes. Returns (group, rig mesh, slot -> bone).
fn drawn_by(rig: &GameRig, drawn: &HashMap<u32, String>, group: &[u32], blend: &[Option<crate::mesh::Blend>], voted: &HashMap<u32, usize>, placed: &[u32]) -> Vec<(u32, usize, Vec<(u32, u16)>)> {
    let mut slots: HashMap<u32, std::collections::BTreeSet<u32>> = HashMap::new();
    for (v, bl) in blend.iter().enumerate() {
        if let (Some((i, w)), Some(&g)) = (bl, group.get(v)) {
            slots.entry(g).or_default().extend((0..4).filter(|&k| w[k] > 1e-4).map(|k| i[k]));
        }
    }
    let mut out = Vec::new();
    for (&g, name) in drawn {
        let Some(mi) = rig.meshes.iter().position(|m| !name.is_empty() && m.name == *name) else { continue };
        // a part on the body the votes could not tie to one list keeps its votes (a mod may skin it on bones of
        // its own choosing, its blend indices then reading no renderer's list); a renderer known from the draw table
        // alone has no game mesh to vote on, so its own list is the only word on its bones
        if !rig.meshes[mi].from_table && (voted.contains_key(&g) || !placed.contains(&g)) {
            continue;
        }
        let m = &rig.meshes[mi];
        let Some(used) = slots.get(&g) else { continue };
        let bones: Option<Vec<(u32, u16)>> = used.iter().map(|&s| m.palette.get(s as usize).filter(|&&bn| (bn as usize) < rig.bones.len()).map(|&bn| (s, bn))).collect();
        if let Some(bones) = bones {
            out.push((g, mi, bones));
        }
    }
    out
}

/// `f(0..n)` worked out on all cores, in order (`min` items at least per thread).
fn par_map<T: Send>(n: usize, min: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let workers = std::thread::available_parallelism().map_or(4, |c| c.get()).min(16).min(n.div_ceil(min.max(1))).max(1);
    if workers == 1 {
        return (0..n).map(f).collect();
    }
    let chunk = n.div_ceil(workers);
    std::thread::scope(|sc| {
        let parts: Vec<_> = (0..workers).map(|w| {
            let f = &f;
            sc.spawn(move || (w * chunk..((w + 1) * chunk).min(n)).map(f).collect::<Vec<T>>())
        }).collect();
        parts.into_iter().flat_map(|h| h.join().unwrap()).collect()
    })
}

/// Moves each vertex group the replay saw drawn by a renderer that stands off the body (`placements`) to where that
/// renderer's bones put it in the rig's bind pose (per vertex, its slots' `slots` by weight; the renderer's place for
/// a slot the rig does not know), its scale as the rig's mesh has it or not, whichever lies on the game's mesh better.
/// A group already lying nearer its renderer's own game mesh where it is stays. Returns the groups moved.
fn place_by_renderer(b: &mut crate::mesh::Builder, rig: &GameRig, grid: &Grid) -> Vec<u32> {
    let places = placements(rig);
    let back = common_at(rig).map(|c| inverse(&c)).unwrap_or_else(ident);
    let s = ZZZ_SCALE as f64;
    let n = b.model.positions.len().min(b.group.len());
    let mut moved = Vec::new();
    for (&g, name) in &b.renderer.clone() {
        let Some(mi) = rig.meshes.iter().position(|m| !name.is_empty() && m.name == *name) else { continue };
        let Some(p) = places.get(mi).copied().flatten() else { continue };
        let vs: Vec<usize> = (0..n).filter(|&v| b.group[v] == g).collect();
        if vs.is_empty() {
            continue;
        }
        let k = rig.meshes[mi].scale as f64;
        // each slot's bone carries the part as it carries the game's mesh (the renderer's place, unless its bind
        // poses put it elsewhere); a vertex goes as its slots' weights say
        let qs: Vec<M> = rig.meshes[mi].slots.iter().map(|q| q.map_or(p, |q| mul(&q, &back))).collect();
        let blend = &b.blend;
        let at_v = |v: usize, q: [f32; 3], k: f64| -> [f32; 3] {
            let o = [q[0] as f64 / s * k, q[1] as f64 / s * k, q[2] as f64 / s * k];
            let (mut w, mut sum) = ([0.0f64; 3], 0.0f64);
            if let Some(Some((i, wt))) = blend.get(v) {
                for j in 0..4 {
                    if wt[j] > 1e-4 {
                        let x = xform(qs.get(i[j] as usize).unwrap_or(&p), o);
                        for c in 0..3 {
                            w[c] += x[c] * wt[j] as f64;
                        }
                        sum += wt[j] as f64;
                    }
                }
            }
            let w = if sum > 1e-9 { w.map(|x| x / sum) } else { xform(&p, o) };
            [(w[0] * s) as f32, (w[1] * s) as f32, (w[2] * s) as f32]
        };
        let turn_v = |v: usize| -> M {
            match blend.get(v) {
                Some(Some((i, wt))) => (0..4).max_by(|&a, &c| wt[a].total_cmp(&wt[c])).and_then(|j| qs.get(i[j] as usize)).copied().unwrap_or(p),
                _ => p,
            }
        };
        let at = |v: usize, k: f64| at_v(v, b.model.positions[v], k);
        let step = (vs.len() / 300).max(1);
        let far = 8.0 * CELL;
        let fit = |k: f64| vs.iter().step_by(step).map(|&v| grid.nearest_at(at(v, k)).map_or(far, |x| x.0.min(far))).sum::<f32>();
        let k = if k > 1e-3 && (k - 1.0).abs() > 1e-3 && fit(k) < fit(1.0) { k } else { 1.0 };
        // some renderers' parts already come in standing where the renderer stands (their bind poses carry the
        // offset): a part that lies on its renderer's own game mesh better where it is stays there
        let own = &rig.meshes[mi].positions;
        if !own.is_empty() {
            let ostep = (own.len() / 4000).max(1);
            let off = |q: [f32; 3]| own.iter().step_by(ostep).map(|o| (o[0] - q[0]).powi(2) + (o[1] - q[1]).powi(2) + (o[2] - q[2]).powi(2)).fold(f32::MAX, f32::min).sqrt().min(far);
            let here: f32 = vs.iter().step_by(step).map(|&v| off(b.model.positions[v])).sum();
            let there: f32 = vs.iter().step_by(step).map(|&v| off(at(v, k))).sum();
            if std::env::var("HUSS_ZZZ_DIAG").is_ok() {
                eprintln!("HUSSPLACE {name} here={:.1} there={:.1} k={k}", here / vs.len().div_ceil(step) as f32, there / vs.len().div_ceil(step) as f32);
            }
            if here <= there {
                continue;
            }
        }
        let new: Vec<([f32; 3], M)> = vs.iter().map(|&v| (at(v, k), turn_v(v))).collect();
        for (&v, (np, q)) in vs.iter().zip(new) {
            b.model.positions[v] = np;
            if let Some(nv) = b.model.normals.get_mut(v) {
                let r = rotate(&q, nv.map(f64::from));
                let l = len3(r).max(1e-12);
                *nv = r.map(|x| (x / l) as f32);
            }
        }
        moved.push(g);
    }
    if std::env::var("HUSS_ZZZ_DIAG").is_ok() {
        eprintln!("HUSSPLACE moved={moved:?}");
    }
    moved
}

/// Adds the renderers the rig has no mesh of but the replay's draw table knows (`renderers`: name -> per bone its
/// Unity path hash and bind pose as 3x4 rows, from the game's mesh copy): a weapon the game keeps in its own Animator,
/// whose bones the rig has from the weapon's file but no mesh. Each gets its bone list (`palette`) and where each
/// bone puts its points in the rig's bind pose (`slots`: the bone's bind world times the bind pose, as for the rig's
/// own meshes), and stands where most of its bones put it. No vertices: what it drew is placed and skinned by its own
/// bones (`place_by_renderer`, `drawn_by`) instead of the body bones nearest to it.
pub(crate) fn add_table_renderers(rig: &mut GameRig, renderers: &HashMap<String, Vec<(u32, [f32; 12])>>) {
    // (a rig mesh read without its bone list, as the umbrella some rigs carry, takes the table's)
    let known = |rig: &GameRig, n: &str| rig.meshes.iter().any(|m| m.name == n && !m.palette.is_empty());
    if renderers.keys().all(|n| known(rig, n)) {
        return;
    }
    // each bone's bind world in metres (parents come first)
    let s = ZZZ_SCALE as f64;
    let mut bw: Vec<M> = Vec::with_capacity(rig.bones.len());
    for b in &rig.bones {
        let l = trs([b.t[0] as f64 / s, b.t[1] as f64 / s, b.t[2] as f64 / s], &quat_mat(b.r.map(f64::from)), b.s.map(f64::from));
        let w = match usize::try_from(b.parent).ok().and_then(|p| bw.get(p)) {
            Some(p) => mul(p, &l),
            None => l,
        };
        bw.push(w);
    }
    // Unity's matrices mirrored into the rig's space as the mesh dumps' are (x)
    let mirror = [-1.0, 1.0, 1.0, 1.0];
    let mut names: Vec<&String> = renderers.keys().collect();
    names.sort();
    for name in names {
        if known(rig, name) {
            continue;
        }
        let (mut palette, mut slots) = (Vec::new(), Vec::new());
        for (h, rows) in &renderers[name] {
            let mut bp = ident();
            for r in 0..3 {
                for c in 0..4 {
                    bp[c * 4 + r] = rows[r * 4 + c] as f64 * mirror[r] * mirror[c];
                }
            }
            match rig.paths.get(h).filter(|&&b| b < bw.len() && b < u16::MAX as usize) {
                Some(&b) => {
                    palette.push(b as u16);
                    slots.push(Some(mul(&bw[b], &bp)));
                }
                None => {
                    palette.push(u16::MAX);
                    slots.push(None);
                }
            }
        }
        // where it stands: where most of its bones put it (they agree but for one bound elsewhere), its scale apart
        let key = |m: &M| m.map(|x| (x * 1000.0).round() as i64);
        let mut counts: HashMap<[i64; 16], (usize, M)> = HashMap::new();
        for q in slots.iter().flatten() {
            counts.entry(key(q)).or_insert((0, *q)).0 += 1;
        }
        let Some((_, mut at)) = counts.into_values().max_by_key(|c| (c.0, key(&c.1))) else { continue };
        let sc = len3([at[0], at[1], at[2]]);
        let mut scale = 1.0;
        if (sc - 1.0).abs() > 1e-3 && sc > 1e-6 {
            for k in 0..12 {
                if k % 4 != 3 {
                    at[k] /= sc;
                }
            }
            scale = sc as f32;
        }
        if let Some(m) = rig.meshes.iter_mut().find(|m| m.name == *name) {
            // its own mesh and place stay; its bones come from the table
            m.palette = palette;
            m.slots = slots;
            continue;
        }
        rig.meshes.push(RigMesh { name: name.clone(), palette, slots, at, scale, from_table: true, ..Default::default() });
    }
}

/// Puts the mod on the game's skeleton (each palette slot voted to a bone), adds the face, and returns the clips.
pub(crate) fn apply(b: &mut crate::mesh::Builder, dir: &Path) -> Result<Vec<Clip>, String> {
    b.say("Reading the game rig");
    crate::cachetrim::touch(dir);
    let mut rig = load_dir(dir)?;
    add_table_renderers(&mut rig, &b.table_bones);
    let grid = Grid::new(&rig);
    let n = b.model.positions.len();
    let placed = place_by_renderer(b, &rig, &grid);

    // a part the mod draws in its renderer's own space is off from the game's mesh by that renderer's scale (the
    // weapons, 2.54) or turn (Alice's swimwear body): a part that lies on the game's vertices clearly better scaled
    // or turned so is taken that way (column-major 3x3s)
    let fixes: Vec<[f32; 9]> = {
        let mut v: Vec<[f32; 9]> = Vec::new();
        for m in &rig.meshes {
            if (m.scale - 1.0).abs() > 1e-3 {
                let k = m.scale;
                v.push([k, 0.0, 0.0, 0.0, k, 0.0, 0.0, 0.0, k]);
            }
            v.extend(m.turn);
        }
        // a buffer stored with y and z swapped (a renderer turned a quarter about x, as some weapon pieces are:
        // Miyabi's handle lies along z in her mod's buffer)
        v.push([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0]);
        v.push([1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0]);
        let mut out: Vec<[f32; 9]> = Vec::new();
        for f in v {
            if !out.iter().any(|o| o.iter().zip(&f).all(|(a, c)| (a - c).abs() < 1e-3)) {
                out.push(f);
            }
        }
        out
    };
    let by = |f: &[f32; 9], p: [f32; 3]| -> [f32; 3] {
        [f[0] * p[0] + f[3] * p[1] + f[6] * p[2], f[1] * p[0] + f[4] * p[1] + f[7] * p[2], f[2] * p[0] + f[5] * p[1] + f[8] * p[2]]
    };
    if !fixes.is_empty() {
        let mut groups: HashMap<u32, Vec<usize>> = HashMap::new();
        for v in 0..n {
            groups.entry(b.group[v]).or_default().push(v);
        }
        let far = 8.0 * CELL;
        let groups: Vec<Vec<usize>> = groups.into_values().collect();
        // each group's fix worked out side by side (they read the model, and each moves only its own vertices)
        let positions = &b.model.positions;
        let picks: Vec<Option<&[f32; 9]>> = par_map(groups.len(), 1, |gi| {
            let vs = &groups[gi];
            let step = (vs.len() / 300).max(1);
            let picked: Vec<usize> = vs.iter().copied().step_by(step).collect();
            let fit = |f: Option<&[f32; 9]>| -> f32 {
                picked
                    .iter()
                    .map(|&v| {
                        let p = positions[v];
                        grid.nearest_at(f.map_or(p, |f| by(f, p))).map_or(far, |x| x.0.min(far))
                    })
                    .sum::<f32>()
                    / picked.len().max(1) as f32
            };
            let now = fit(None);
            if now < 0.05 {
                return None;
            }
            fixes.iter().zip(par_map(fixes.len(), 1, |i| fit(Some(&fixes[i])))).min_by(|a, c| a.1.total_cmp(&c.1)).filter(|(_, d)| *d < CELL * 0.5 && d * 3.0 < now).map(|x| x.0)
        });
        for (vs, f) in groups.iter().zip(picks) {
            if let Some(f) = f {
                for &v in vs {
                    b.model.positions[v] = by(f, b.model.positions[v]);
                    if let Some(n) = b.model.normals.get_mut(v) {
                        let t = by(f, *n);
                        let l = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt().max(1e-12);
                        *n = t.map(|x| x / l);
                    }
                }
            }
        }
    }

    let mut stray = stray_groups(&rig, &grid, &b.model.positions, &b.group);
    // HUSS_ZZZ_DIAG=1: how far each part lies from the game's mesh (the sweep example reads these lines)
    if std::env::var("HUSS_ZZZ_DIAG").is_ok() {
        let mut groups: HashMap<u32, Vec<usize>> = HashMap::new();
        for v in 0..n {
            groups.entry(b.group[v]).or_default().push(v);
        }
        let far = 8.0 * CELL;
        for (g, vs) in &groups {
            let step = (vs.len() / 300).max(1);
            let d: Vec<f32> = vs.iter().step_by(step).map(|&v| grid.nearest_at(b.model.positions[v]).map_or(far, |x| x.0.min(far))).collect();
            let mean = d.iter().sum::<f32>() / d.len().max(1) as f32;
            let off = d.iter().filter(|&&x| x > CELL).count() as f32 / d.len().max(1) as f32;
            eprintln!("HUSSDIAG part={g} verts={} mean={mean:.4} off={off:.2} blend={}", vs.len(), vs.iter().filter(|&&v| b.blend[v].is_some()).count());
        }
    }
    // vote: each mod vertex's slots get the bones of the nearest game vertex
    let mut votes: HashMap<(u32, u32), HashMap<u16, f32>> = HashMap::new();
    let positions = &b.model.positions;
    let near: Vec<Option<&[(u16, f32)]>> = par_map(n, 512, |v| grid.nearest(positions[v]));
    for v in 0..n {
        let s = near[v];
        let (Some((idx, w)), Some(s)) = (b.blend[v], s) else { continue };
        for k in 0..4 {
            if w[k] > 1e-4 {
                let e = votes.entry((b.group[v], idx[k])).or_default();
                for &(bone, wb) in s {
                    *e.entry(bone).or_insert(0.0) += w[k].min(wb);
                }
            }
        }
    }
    let (mut map, mut renderers) = slot_bones(&rig, &votes, &b.group, &b.blend);
    // a part the replay saw drawn by one renderer reads its blend indices in that renderer's bone list, as the game's
    // skin pass does, when the votes found no list (it lies off the game's mesh: a remade weapon) or it was placed by
    // that renderer above
    for (g, mi, bones) in drawn_by(&rig, &b.renderer, &b.group[..n], &b.blend[..n], &renderers, &placed) {
        for (slot, bone) in bones {
            map.insert((g, slot), bone);
        }
        renderers.insert(g, mi);
    }
    let pack = |l: &mut Vec<(u16, f32)>| -> ([u16; 4], [f32; 4]) {
        l.sort_by(|a, c| c.1.total_cmp(&a.1));
        l.truncate(4);
        let t: f32 = l.iter().map(|x| x.1).sum::<f32>().max(1e-6);
        let (mut j, mut w) = ([0u16; 4], [0f32; 4]);
        for (k, &(bone, wi)) in l.iter().enumerate() {
            j[k] = bone;
            w[k] = wi / t;
        }
        (j, w)
    };
    let root = biped(&rig.bones, "pelvis").unwrap_or(0) as u16;
    let rigid = rigid_groups(&rig, &b.model.positions[..n], &b.group[..n], &b.blend[..n], &near);
    b.model.joints.clear();
    b.model.weights.clear();
    for v in 0..n {
        let mut l: Vec<(u16, f32)> = Vec::new();
        if let Some(&bone) = rigid.get(&b.group[v]) {
            l.push((bone, 1.0));
        }
        if let Some((idx, w)) = b.blend[v] {
            for k in 0..4 {
                if w[k] > 1e-4
                    && let Some(&bone) = map.get(&(b.group[v], idx[k]))
                {
                    match l.iter_mut().find(|x| x.0 == bone) {
                        Some(x) => x.1 += w[k],
                        None => l.push((bone, w[k])),
                    }
                }
            }
        }
        if l.is_empty() {
            l = near[v].map(|s| s.to_vec()).unwrap_or_else(|| vec![(root, 1.0)]);
        }
        let (j, w) = pack(&mut l);
        b.model.joints.push(j);
        b.model.weights.push(w);
    }

    // a part the mod draws as the game has it but with no colour map of its own takes the game's
    dress_bare_parts(b, dir, &rig, &renderers);
    // the game's own meshes for what the mod leaves to the game (a texture-only mod, or one that replaces a piece),
    // when there is no original from the asset repo
    if std::env::var("HUSS_ZZZ_DIAG").is_ok() {
        eprintln!("HUSSLOOSE game_body={} pieces={:?}", b.game_body.is_some(), b.pieces);
    }
    if b.game_body.is_some() || b.pieces.is_some() {
        // what it stands beside the character is no longer apart from it
        let moved = place_loose(b, &rig, b.pieces.unwrap_or(u32::MAX - 1));
        stray.retain(|g| !moved.contains(g));
    }
    if let Some(touched) = b.game_body.clone() {
        add_body(b, &rig, dir, &touched, root);
    }

    // the game's face material and its shadow map (when the agent's materials were read)
    let mats = crate::material::Set::load(dir);
    let face_mat = mats.as_ref().and_then(|s| s.face()).cloned();
    let face_map = face_mat.as_ref().and_then(|_| crate::material::read_png(&dir.join(crate::material::FACE_MAP), false).ok()).map(|mut i| {
        i.linear = true;
        b.push_image(i)
    });
    // the face (and its bones), from the game: mods leave it as the game draws it, where the game drew it as its face
    for m in rig.meshes.iter().filter(|m| m.name.to_lowercase().ends_with("_face") && keeps_face(b.faces_kept.as_ref(), &m.name)) {
        let first = b.model.positions.len() as u32;
        b.model.positions.extend_from_slice(&m.positions);
        b.model.normals.extend_from_slice(&m.normals);
        b.model.uvs.extend_from_slice(&m.uvs);
        // the eye layers take their colour from the game's table, in place of the marks
        b.model.colors.extend(m.colors.iter().map(|&c| if c[1] < 16 && c[0] != 255 { eye_table(c[0]) } else { c }));
        for s in &m.skin {
            let mut l = if s.is_empty() { vec![(root, 1.0)] } else { s.clone() };
            let (j, w) = pack(&mut l);
            b.model.joints.push(j);
            b.model.weights.push(w);
        }
        for (name, moves) in &m.shapes {
            if moves.is_empty() {
                continue;
            }
            b.model.morphs.push(huss_core::model::Morph {
                name: name.clone(),
                hash: crc32(name),
                vertices: moves.iter().map(|x| x.0 + first).collect(),
                deltas: moves.iter().map(|x| x.1).collect(),
            });
        }
        b.blend.extend(std::iter::repeat_n(None, m.positions.len()));
        b.group.extend(std::iter::repeat_n(u32::MAX, m.positions.len()));
        let agent = b.agent.clone().unwrap_or_default();
        let tex = b.face_tex.and_then(|t| b.model.images.get(t as usize));
        for (label, idx, role, front) in face_layers(m, &rig.bones, tex) {
            if idx.is_empty() {
                continue;
            }
            let game = (matches!(label, "Face" | "Eye whites") && face_map.is_some()).then(|| face_mat.as_ref().map(|fm| Box::new(fm.game_material(face_map, None)))).flatten();
            let start = b.model.indices.len() as u32;
            b.model.indices.extend(idx.iter().map(|i| i + first));
            b.model.parts.push(huss_core::model::Part {
                // named like the mod's parts so the agent's name comes off with theirs ("Face")
                name: format!("{agent}{label}"),
                start_index: start,
                index_count: idx.len() as u32,
                start_vertex: first,
                vertex_count: m.positions.len() as u32,
                texture: b.face_tex,
                visible: true,
                // the game draws the eye layers without an alpha test (their alpha shapes the blend)
                alpha: if game.is_some() || matches!(role, huss_core::model::Role::Eye | huss_core::model::Role::Highlight | huss_core::model::Role::Multiply | huss_core::model::Role::EyeShadow | huss_core::model::Role::EyeLayer) {
                    huss_core::model::Alpha::Opaque
                } else {
                    huss_core::model::Alpha::Cutout
                },
                cutoff: 0.5,
                front,
                // the game keeps a face lit flat (its own shadow comes from a face shadow map, not the light)
                flat: game.is_none(),
                vertex_color: role == huss_core::model::Role::EyeLayer,
                role,
                game_material: game,
                ..Default::default()
            });
        }
    }
    // what the game draws apart from the character (a skill's effect, a companion) starts hidden
    if !stray.is_empty() {
        let mut hidden = Vec::new();
        for p in b.model.parts.iter_mut() {
            let first = b.model.indices.get(p.start_index as usize).map(|&i| i as usize);
            if p.visible && first.is_some_and(|v| b.group.get(v).is_some_and(|g| stray.contains(g))) {
                p.visible = false;
                hidden.push(crate::mesh::untag(&p.name).to_string());
            }
        }
        if !hidden.is_empty() {
            b.warnings.push(format!("Hidden, as they lie far from the character (the game draws them apart from it): {}", hidden.join(", ")));
        }
    }
    b.model.bones = rig.bones.clone();

    b.say("Reading the game animations");
    let (clips, warn) = load_clips(dir, &rig);
    b.warnings.extend(warn);
    Ok(main_set(clips))
}

/// Whether a game mesh is drawn as the body by `add_body` (not the face, its shadow helper, the brows or a weapon).
/// A mod that replaces only pieces the game draws off the body (a weapon, a shield, a gun): Huss shows them, the
/// point of the mod, standing on the floor beside the character, still. Held where the game holds it, it would
/// often be out of sight (most poses put the weapon away) or bent between the hand's and the body's bones, and a
/// piece remade in a space of its own lies nowhere on the game's model at all. Pieces that lie together (a blade in
/// its sheath) move together.
fn place_loose(b: &mut crate::mesh::Builder, rig: &GameRig, mine: u32) -> Vec<u32> {
    type Cells = HashMap<(i32, i32, i32), Vec<[f32; 3]>>;
    let near_in = |cells: &Cells, p: [f32; 3], r: f32| {
        let (cx, cy, cz) = cell(p);
        let k = (r / CELL).ceil() as i32;
        (-k..=k).any(|dx| (-k..=k).any(|dy| (-k..=k).any(|dz| cells.get(&(cx + dx, cy + dy, cz + dz)).is_some_and(|v| v.iter().any(|q| (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) + (q[2] - p[2]).powi(2) <= r * r)))))
    };
    let (mut body, mut other): (Cells, Cells) = (HashMap::new(), HashMap::new());
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for m in rig.meshes.iter().filter(|m| !is_face(&m.name.to_lowercase())) {
        let on = body_mesh(&m.name);
        for p in &m.positions {
            if on {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            let e = if on { &mut body } else { &mut other }.entry(cell(*p)).or_default();
            if e.len() < 64 {
                e.push(*p);
            }
        }
    }
    if lo[0] > hi[0] {
        return Vec::new();
    }
    let mut groups: HashMap<u32, Vec<usize>> = HashMap::new();
    for v in 0..b.model.positions.len() {
        if b.group[v] < mine {
            groups.entry(b.group[v]).or_default().push(v);
        }
    }
    let shown = |b: &crate::mesh::Builder, g: u32| b.model.parts.iter().any(|p| p.visible && p.vertex_count > 0 && b.group.get(p.start_vertex as usize) == Some(&g));
    let mut loose: Vec<(u32, [f32; 3], [f32; 3])> = Vec::new();
    let mut keys: Vec<u32> = groups.keys().copied().filter(|&g| shown(b, g)).collect();
    keys.sort();
    for g in keys {
        let vs = &groups[&g];
        let step = (vs.len() / 300).max(1);
        let (mut on, mut off_body, mut all) = (0usize, 0usize, 0usize);
        for &v in vs.iter().step_by(step) {
            let p = b.model.positions[v];
            all += 1;
            if near_in(&body, p, 2.0 * CELL) {
                on += 1;
            } else if near_in(&other, p, 2.0 * CELL) {
                off_body += 1;
            }
        }
        let (mut glo, mut ghi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &v in vs {
            let p = b.model.positions[v];
            for k in 0..3 {
                glo[k] = glo[k].min(p[k]);
                ghi[k] = ghi[k].max(p[k]);
            }
        }
        // loose: lying on the game's weapon more than on its body, nowhere near the character, or reaching well
        // under the floor (in a space of its own); anything else (a hair, boots, a hat) is drawn where it is
        let far = vs.iter().step_by(step).filter(|&&v| !near_in(&body, b.model.positions[v], 4.0 * CELL) && !near_in(&other, b.model.positions[v], 4.0 * CELL)).count();
        if std::env::var("HUSS_ZZZ_DIAG").is_ok() {
            eprintln!("HUSSLOOSE group={g} on={on} weapon={off_body} far={far} of={all} low={} floor={}", glo[1], lo[1]);
        }
        // far bigger than the character: a skill's effect, left to be hidden as one
        if (0..3).any(|k| ghi[k] - glo[k] > 2.0 * (hi[1] - lo[1])) {
            return Vec::new();
        }
        if !(off_body > on || far * 10 >= all * 9 || glo[1] < lo[1] - 2.0 * CELL) {
            continue;
        }
        loose.push((g, glo, ghi));
    }
    // only a mod of such pieces alone (a weapon mod): one that also dresses the body may hang a cape or wings far
    // from it, which stay where the mod puts them
    if loose.is_empty() || loose.len() < groups.keys().filter(|&&g| shown(b, g)).count() {
        return Vec::new();
    }
    // pieces whose boxes touch go together
    let mut set: Vec<usize> = (0..loose.len()).collect();
    let touch = |a: &(u32, [f32; 3], [f32; 3]), c: &(u32, [f32; 3], [f32; 3])| (0..3).all(|k| a.1[k] <= c.2[k] + CELL && c.1[k] <= a.2[k] + CELL);
    for i in 0..loose.len() {
        for j in 0..i {
            if touch(&loose[i], &loose[j]) {
                let (from, to) = (set[i], set[j]);
                for s in set.iter_mut() {
                    if *s == from {
                        *s = to;
                    }
                }
            }
        }
    }
    let still = rig.bones.iter().position(|x| x.parent < 0).unwrap_or(0) as u16;
    let mut x = hi[0] + 4.0 * CELL;
    let mut heads: Vec<usize> = set.clone();
    heads.sort();
    heads.dedup();
    for h in heads {
        let members: Vec<u32> = (0..loose.len()).filter(|&i| set[i] == h).map(|i| loose[i].0).collect();
        let verts: Vec<usize> = members.iter().flat_map(|g| groups[g].iter().copied()).collect();
        let bounds = |b: &crate::mesh::Builder| {
            let (mut clo, mut chi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for &v in &verts {
                let p = b.model.positions[v];
                for k in 0..3 {
                    clo[k] = clo[k].min(p[k]);
                    chi[k] = chi[k].max(p[k]);
                }
            }
            (clo, chi)
        };
        // upright: its longest side turned a quarter to stand along y (a katana lying across, a gun), so the
        // picture keeps the character's height and width
        let (clo, chi) = bounds(b);
        let long = (0..3).max_by(|&a, &c| (chi[a] - clo[a]).total_cmp(&(chi[c] - clo[c]))).unwrap_or(1);
        if long != 1 {
            let turn = |q: [f32; 3]| if long == 0 { [-q[1], q[0], q[2]] } else { [q[0], q[2], -q[1]] };
            for &v in &verts {
                b.model.positions[v] = turn(b.model.positions[v]);
                if let Some(n) = b.model.normals.get_mut(v) {
                    *n = turn(*n);
                }
            }
        }
        let (clo, chi) = bounds(b);
        let shift = [x - clo[0], lo[1] - clo[1], -(clo[2] + chi[2]) / 2.0];
        x += chi[0] - clo[0] + 2.0 * CELL;
        for &v in &verts {
            let p = &mut b.model.positions[v];
            for k in 0..3 {
                p[k] += shift[k];
            }
            b.model.joints[v] = [still, 0, 0, 0];
            b.model.weights[v] = [1.0, 0.0, 0.0, 0.0];
        }
    }
    loose.iter().map(|l| l.0).collect()
}

fn body_mesh(name: &str) -> bool {
    let l = name.to_lowercase();
    // Miyabi's pet floats above her in the bind pose, where the game does not show it
    !(is_face(&l) || l.contains("eyebrow") || l.contains("weapon") || l.ends_with("_pet"))
}

/// The share of a mesh's vertices that lie on the mod's own drawn geometry (`near` tells).
fn covered(m: &RigMesh, near: &dyn Fn([f32; 3]) -> bool) -> f32 {
    let step = (m.positions.len() / 400).max(1);
    let picked: Vec<&[f32; 3]> = m.positions.iter().step_by(step).collect();
    picked.iter().filter(|p| near(***p)).count() as f32 / picked.len().max(1) as f32
}

/// Which of the rig's body meshes the game still draws under the mod: those its own geometry does not lie on, as
/// long as every hash the mod draws or hides (`touched`, one game mesh each) is accounted for: by the body mesh its
/// parts cover, by its parts lying off the body (a weapon or an accessory), or by its index ranges fitting one mesh
/// only. When that cannot be told, none (the mod may hide what would show).
fn left_to_game(rig: &GameRig, b: &crate::mesh::Builder, touched: &[crate::mesh::Touched], layouts: Option<&HashMap<String, Vec<[u32; 2]>>>) -> Vec<usize> {
    type Cells = HashMap<(i32, i32, i32), Vec<[f32; 3]>>;
    let near_in = |cells: &Cells, p: [f32; 3]| {
        let (cx, cy, cz) = cell(p);
        (-1..=1).any(|dx| (-1..=1).any(|dy| (-1..=1).any(|dz| cells.get(&(cx + dx, cy + dy, cz + dz)).is_some_and(|v| v.iter().any(|q| (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) + (q[2] - p[2]).powi(2) <= CELL * CELL)))))
    };
    // the vertices of some of the mod's parts, by cell
    let part_cells = |parts: &mut dyn Iterator<Item = usize>| {
        let mut cells: Cells = HashMap::new();
        for pi in parts {
            let p = &b.model.parts[pi];
            for &i in &b.model.indices[p.start_index as usize..(p.start_index + p.index_count) as usize] {
                let v = b.model.positions[i as usize];
                let e = cells.entry(cell(v)).or_default();
                if e.len() < 64 {
                    e.push(v);
                }
            }
        }
        cells
    };
    let all = part_cells(&mut (0..b.model.parts.len()));
    let body: Vec<usize> = (0..rig.meshes.len()).filter(|&i| body_mesh(&rig.meshes[i].name) && !rig.meshes[i].indices.is_empty()).collect();
    let cover: Vec<(usize, f32)> = body.iter().map(|&i| (i, covered(&rig.meshes[i], &|p| near_in(&all, p)))).collect();
    if std::env::var("HUSS_ZZZ_DIAG").is_ok() {
        eprintln!("HUSSBODY cover {:?}", cover.iter().map(|&(i, c)| (rig.meshes[i].name.as_str(), c)).collect::<Vec<_>>());
    }
    let taken: Vec<usize> = cover.iter().filter(|x| x.1 > 0.25).map(|x| x.0).collect();
    // what the game still draws in the end: a mesh no hash of the mod touches shows in game whatever lies near it (hair
    // under a hat), unless the mod's geometry lies on most of it (an older game drew it as part of a mesh the mod
    // redraws)
    let redrawn: Vec<usize> = cover.iter().filter(|x| x.1 > 0.6).map(|x| x.0).collect();
    // the body's vertices, by cell, to tell a part on the body from one off it
    let mut body_cells: Cells = HashMap::new();
    for &i in &body {
        for &v in &rig.meshes[i].positions {
            let e = body_cells.entry(cell(v)).or_default();
            if e.len() < 64 {
                e.push(v);
            }
        }
    }
    // the mesh's submeshes as an older game had them (`layouts`) or as this one has them (`mesh_sizes`): a hash fits a
    // mesh when its first indices and index counts are that mesh's, in either
    let sizes = crate::extract::entry(&b.agent.clone().unwrap_or_default()).map(|e| &e.mesh_sizes);
    let fits = |g: &crate::extract::ModLayout, name: &str| {
        let now: Option<Vec<[u32; 2]>> = sizes.and_then(|m| m.get(name)).map(|m| m.subs.iter().map(|s| [s[0], s[1]]).collect());
        let all: Vec<&[[u32; 2]]> = layouts.and_then(|l| l.get(name)).map(|v| v.as_slice()).into_iter().chain(now.as_deref()).collect();
        if all.is_empty() {
            return true;
        }
        !(g.firsts.iter().all(|&f| f == 0) && g.counts.is_empty())
            && all.iter().any(|subs| g.firsts.iter().all(|f| subs.iter().any(|s| s[0] == *f)) && g.counts.iter().all(|c| subs.iter().any(|s| s[1] == *c)))
    };
    // a hash whose index ranges are those of one of the rig's meshes only (the face's three, the hair's two) is that
    // mesh's, whatever the mod draws on it (a face reaching up under the hair is not the hair)
    let known = |name: &str| layouts.is_some_and(|l| l.contains_key(name)) || sizes.is_some_and(|m| m.contains_key(name));
    let mut accounted: Vec<usize> = Vec::new();
    for t in touched {
        let exact: Vec<usize> = (0..rig.meshes.len()).filter(|&i| !t.layout.firsts.is_empty() && known(&rig.meshes[i].name) && fits(&t.layout, &rig.meshes[i].name)).collect();
        if let [i] = exact[..] {
            if body.contains(&i) && !accounted.contains(&i) {
                accounted.push(i);
            }
            continue;
        }
        if !t.parts.is_empty() {
            let mine = part_cells(&mut t.parts.iter().copied());
            // the body mesh it covers most
            if let Some((i, c)) = body.iter().map(|&i| (i, covered(&rig.meshes[i], &|p| near_in(&mine, p)))).max_by(|a, c| a.1.total_cmp(&c.1))
                && c > 0.25
            {
                if !accounted.contains(&i) {
                    accounted.push(i);
                }
                continue;
            }
            // off the body: a weapon or an accessory, not one of the body's meshes
            let pts: Vec<[f32; 3]> = mine.values().flatten().copied().collect();
            let on = pts.iter().filter(|&&p| near_in(&body_cells, p)).count();
            if pts.is_empty() || on * 2 < pts.len() {
                continue;
            }
        }
        let mut cand: Vec<usize> = body.iter().copied().filter(|&i| !taken.contains(&i) && !accounted.contains(&i) && fits(&t.layout, &rig.meshes[i].name)).collect();
        // (a hash that hides a mesh the mod's geometry lies on: that mesh, when its index ranges are that one's only)
        if cand.is_empty() {
            cand = body.iter().copied().filter(|&i| !accounted.contains(&i) && fits(&t.layout, &rig.meshes[i].name)).collect();
        }
        if cand.len() == 1 {
            accounted.push(cand[0]);
            continue;
        }
        // a hash that may hide any of the body's meshes: none can be drawn safely
        if std::env::var("HUSS_ZZZ_DIAG").is_ok() {
            eprintln!("HUSSBODY unresolved hash {:?} parts {:?} candidates {}", t.layout, t.parts, cand.len());
        }
        return Vec::new();
    }
    body.into_iter().filter(|i| !accounted.contains(i) && !redrawn.contains(i)).collect()
}

/// The game textures for a mesh's submesh: its material (`MAT_<mesh>`, a second submesh's `MAT_<mesh>_T`) and the
/// colour, light and normal maps named after the material's light map; with no such material, the agent's colour
/// map sharing the most words with the mesh's name.
fn textures_for<'m>(mesh: &str, slot: u32, mats: Option<&'m crate::material::Set>, have: &[String]) -> (Option<&'m crate::material::Mat>, Option<String>) {
    let l = mesh.to_lowercase();
    let std: Vec<&crate::material::Mat> = mats.map(|s| s.mats.iter().filter(|m| m.shader == "standard").collect()).unwrap_or_default();
    let want = if slot == 0 { vec![format!("mat_{l}")] } else { vec![format!("mat_{l}_t"), format!("mat_{l}")] };
    let mat = want.iter().find_map(|w| std.iter().copied().find(|m| m.name.to_lowercase() == *w));
    let has = |n: &str| have.iter().find(|h| h.eq_ignore_ascii_case(n)).cloned();
    if let Some(m) = mat
        && let Some(lm) = &m.light_map
        && let Some(stem) = lm.strip_suffix("_M").or_else(|| lm.strip_suffix("_m"))
        && let Some(d) = has(&format!("{stem}_D"))
    {
        return (Some(m), Some(d));
    }
    // by words: Robin_Hair -> Robin_Hair_D, else a body map (not the weapon's, an outfit's or the face's)
    let words: Vec<String> = l.split('_').filter(|w| !w.is_empty()).map(|w| w.trim_end_matches(|c: char| c.is_ascii_digit()).to_string()).filter(|w| !w.is_empty()).collect();
    let mut best: Option<(i32, &String)> = None;
    for h in have.iter().filter(|h| h.to_lowercase().ends_with("_d")) {
        let hl = h.to_lowercase();
        let hw: Vec<String> = hl.trim_end_matches("_d").split('_').map(|w| w.trim_end_matches(|c: char| c.is_ascii_digit()).trim_start_matches("map").to_string()).filter(|w| !w.is_empty()).collect();
        if hw.iter().any(|w| (w == "weapon" || w == "face") && !words.contains(w)) {
            continue;
        }
        let shared = hw.iter().filter(|w| words.contains(w)).count() as i32;
        let extra = hw.iter().filter(|w| !words.contains(w)).count() as i32;
        let score = shared * 4 - extra;
        if best.is_none_or(|(s, n)| score > s || (score == s && h < n)) {
            best = Some((score, h));
        }
    }
    let d = best.map(|(_, h)| h.clone());
    // the material that goes with that map
    let mat = mat.or_else(|| d.as_ref().and_then(|d| std.iter().copied().find(|m| m.light_map.as_ref().is_some_and(|lm| lm.trim_end_matches("_M").eq_ignore_ascii_case(d.trim_end_matches("_D"))))));
    (mat, d)
}

/// The game's own textures of `agent` (read from the game once into the rig folder, see
/// extract::extract_textures): their folder and names (no `.png`).
fn game_textures(b: &mut crate::mesh::Builder, dir: &Path, agent: &str) -> (PathBuf, Vec<String>) {
    let tex_dir = dir.join(crate::extract::TEXTURES);
    if !tex_dir.join(crate::extract::TEXTURES_DONE).is_file() && !dir.join("textures-error.txt").exists() && std::env::var_os("HUSS_NO_GAME_RIG").is_none() && crate::extract::can_extract(agent) {
        let say = |s: &str| b.say(s);
        if let Err(e) = crate::extract::extract_textures(agent, dir, &say) {
            let _ = std::fs::write(dir.join("textures-error.txt"), &e);
            b.warnings.push(e);
        }
    }
    let have: Vec<String> = std::fs::read_dir(&tex_dir)
        .map(|r| r.flatten().filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".png").map(str::to_string))).collect())
        .unwrap_or_default();
    (tex_dir, have)
}

/// The game mesh and submesh a mod's part is, by its size: the one submesh in `sizes` (the game's meshes as the game
/// has them now) with as many indices as the part, and as many vertices as the part's buffer. A part exported from the
/// game unchanged has both (a weapon the mod moves but does not repaint); a part the modder made does not.
fn game_mesh_of(sizes: &HashMap<String, crate::extract::MeshSize>, index_count: u32, vertex_count: u32) -> Option<(&str, u32)> {
    let mut found = sizes.iter().flat_map(|(name, m)| m.subs.iter().enumerate().filter(move |(_, s)| s[1] == index_count && (s[2] == vertex_count || m.verts == vertex_count)).map(move |(i, _)| (name.as_str(), i as u32)));
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// The submesh of a game mesh a part drawn with `match_first_index = first` stands for: the one starting there, else
/// the one starting nearest before it (a mod's first indices follow its own, edited, mesh), else the first.
fn closest_sub(size: Option<&crate::extract::MeshSize>, first: Option<u32>) -> u32 {
    let (Some(m), Some(f)) = (size, first) else { return 0 };
    m.subs.iter().enumerate().filter(|(_, s)| s[0] <= f).max_by_key(|(_, s)| s[0]).map_or(0, |(i, _)| i as u32)
}

/// Gives a part the mod draws with no colour map anywhere (not in the mod, not in the asset repo: a weapon the mod
/// moves or reshapes but leaves the game's texture on) the game's own colour map of the game mesh it replaces: the one
/// game submesh of its exact size, else the renderer its skinning was found to be (`renderers`, by `slot_bones`), at
/// the submesh its first index points at.
fn dress_bare_parts(b: &mut crate::mesh::Builder, dir: &Path, rig: &GameRig, renderers: &HashMap<u32, usize>) {
    let agent = b.agent.clone().unwrap_or_default();
    let Some(e) = crate::extract::entry(&agent) else { return };
    let mut bare: Vec<(usize, String, u32)> = Vec::new();
    for (i, p) in b.model.parts.iter().enumerate().filter(|(_, p)| p.texture.is_none() && p.index_count >= 3) {
        if let Some((m, slot)) = game_mesh_of(&e.mesh_sizes, p.index_count, p.vertex_count) {
            bare.push((i, m.to_string(), slot));
            continue;
        }
        let group = b.model.indices.get(p.start_index as usize).and_then(|&v| b.group.get(v as usize));
        if let Some(m) = group.and_then(|g| renderers.get(g)).map(|&mi| &rig.meshes[mi])
            && !is_face(&m.name.to_lowercase())
        {
            bare.push((i, m.name.clone(), closest_sub(e.mesh_sizes.get(&m.name), b.part_first.get(&i).copied())));
        }
    }
    if bare.is_empty() {
        return;
    }
    let (tex_dir, have) = game_textures(b, dir, &agent);
    let mats = crate::material::Set::load(dir);
    let mut images: HashMap<String, Option<u32>> = HashMap::new();
    for (i, mesh, slot) in bare {
        let (_, d) = textures_for(&mesh, slot, mats.as_ref(), &have);
        let Some(d) = d else { continue };
        let t = *images.entry(d.clone()).or_insert_with(|| crate::material::read_png(&tex_dir.join(format!("{d}.png")), true).ok().map(|img| b.push_image(img)));
        if t.is_some() {
            b.model.parts[i].texture = t;
        }
    }
}

/// Adds the rig's body meshes the game still draws under the mod (see `left_to_game`), with the game's own textures
/// (read from the game once, see extract::extract_textures), or the mod's where it swaps them.
fn add_body(b: &mut crate::mesh::Builder, rig: &GameRig, dir: &Path, touched: &[crate::mesh::Touched], root: u16) {
    let agent = b.agent.clone().unwrap_or_default();
    let layouts = crate::extract::entry(&agent).map(|e| &e.layouts);
    let keep = left_to_game(rig, b, touched, layouts);
    if std::env::var("HUSS_ZZZ_DIAG").is_ok() {
        eprintln!("HUSSBODY {} touched, keeps {:?}", touched.len(), keep.iter().map(|&i| rig.meshes[i].name.as_str()).collect::<Vec<_>>());
    }
    if keep.is_empty() && b.face_tex.is_some() {
        return;
    }
    // the game's textures for them (and the face, when the mod has no colour map for it), read once
    let (tex_dir, have) = game_textures(b, dir, &agent);
    if b.face_tex.is_none()
        && let Some(face) = have.iter().find(|h| h.to_lowercase().ends_with("_face_d"))
        && let Ok(img) = crate::material::read_png(&tex_dir.join(format!("{face}.png")), true)
    {
        b.face_tex = Some(b.push_image(img));
    }
    let mats = crate::material::Set::load(dir);
    let mut images: HashMap<String, Option<u32>> = HashMap::new();
    let mut image = |b: &mut crate::mesh::Builder, name: &str, linear: bool| -> Option<u32> {
        if let Some(&i) = images.get(name) {
            return i;
        }
        // a texture the mod swaps for the game's own looks like it: the mod's then
        let got = crate::material::read_png(&tex_dir.join(format!("{name}.png")), true).ok().map(|mut img| {
            img.linear = linear;
            match (!linear).then(|| b.swap_for(&img)).flatten() {
                Some(i) => i,
                None => b.push_image(img),
            }
        });
        images.insert(name.to_string(), got);
        got
    };
    b.say("Adding the game's own model");
    for mi in keep {
        let m = &rig.meshes[mi];
        let first = b.model.positions.len() as u32;
        b.model.positions.extend_from_slice(&m.positions);
        b.model.normals.extend_from_slice(&m.normals);
        b.model.uvs.extend_from_slice(&m.uvs);
        b.model.colors.extend_from_slice(&m.colors);
        for s in &m.skin {
            let mut l: Vec<(u16, f32)> = if s.is_empty() { vec![(root, 1.0)] } else { s.clone() };
            l.sort_by(|a, c| c.1.total_cmp(&a.1));
            l.truncate(4);
            let t: f32 = l.iter().map(|x| x.1).sum::<f32>().max(1e-6);
            let (mut j, mut w) = ([0u16; 4], [0f32; 4]);
            for (k, &(bone, wi)) in l.iter().enumerate() {
                j[k] = bone;
                w[k] = wi / t;
            }
            b.model.joints.push(j);
            b.model.weights.push(w);
        }
        b.blend.extend(std::iter::repeat_n(None, m.positions.len()));
        b.group.extend(std::iter::repeat_n(u32::MAX - 1, m.positions.len()));
        let subs = if m.subs.is_empty() { vec![(0, 0, m.indices.len() as u32)] } else { m.subs.clone() };
        for (slot, start, count) in subs {
            if count < 3 {
                continue;
            }
            let (mat, d) = textures_for(&m.name, slot, mats.as_ref(), &have);
            let texture = d.as_deref().and_then(|d| image(b, d, false));
            let stem = d.as_deref().map(|d| d.trim_end_matches("_D").to_string());
            let light = stem.as_deref().and_then(|s| have.iter().find(|h| h.eq_ignore_ascii_case(&format!("{s}_M"))).cloned()).and_then(|n| image(b, &n, true));
            let at = b.model.indices.len() as u32;
            b.model.indices.extend(m.indices[start as usize..(start + count) as usize].iter().map(|i| i + first));
            // "Lindverne_Body_1" -> "Body 1"; a second submesh gets a number
            let code = crate::extract::entry(&agent).map(|e| crate::extract::code_of(&e.avatar).to_string()).unwrap_or_default();
            let bare = m.name.strip_prefix(&format!("{code}_")).unwrap_or(&m.name).replace('_', " ");
            let name = if slot > 0 { format!("{bare} {}", slot + 1) } else { bare };
            b.model.parts.push(huss_core::model::Part {
                name,
                start_index: at,
                index_count: count - count % 3,
                start_vertex: first,
                vertex_count: m.positions.len() as u32,
                texture,
                visible: true,
                alpha: huss_core::model::Alpha::Opaque,
                cutoff: 0.5,
                game_material: mat.map(|mt| Box::new(mt.game_material(light, None))),
                ..Default::default()
            });
        }
    }
}

#[cfg(test)]
mod body_tests {
    use super::*;

    #[test]
    fn a_hash_with_the_faces_index_ranges_is_the_face_though_it_reaches_the_hair() {
        let block = |y0: f32| -> Vec<[f32; 3]> { (0..5).flat_map(|i| (0..5).map(move |j| [i as f32 * 3.0, y0 + j as f32 * 3.0, 0.0])).collect() };
        let mesh = |name: &str, y0: f32| RigMesh { name: name.into(), positions: block(y0), indices: vec![0, 1, 2], ..Default::default() };
        let r = GameRig { meshes: vec![mesh("X_Body", 0.0), mesh("X_Hair", 140.0), mesh("X_Face", 140.0)], bones: Vec::new(), paths: HashMap::new() };
        let layouts: HashMap<String, Vec<[u32; 2]>> = [("X_Body", vec![[0, 300]]), ("X_Hair", vec![[0, 90], [90, 60]]), ("X_Face", vec![[0, 30], [30, 12], [42, 6]])].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        // the mod's body on the body, and its face (drawn on the face's hash) reaching up over where the hair is
        let mut b = crate::mesh::Builder::new("t");
        for (y0, _) in [(0.0f32, 0), (149.0, 1)] {
            let first = b.model.positions.len() as u32;
            b.model.positions.extend(block(y0));
            let start = b.model.indices.len() as u32;
            b.model.indices.extend((0..25).map(|i| first + i));
            b.model.parts.push(huss_core::model::Part { start_index: start, index_count: 24, start_vertex: first, vertex_count: 25, ..Default::default() });
        }
        let touched = vec![
            crate::mesh::Touched { layout: crate::extract::ModLayout { firsts: vec![0], counts: vec![300] }, parts: vec![0] },
            crate::mesh::Touched { layout: crate::extract::ModLayout { firsts: vec![0, 30, 42], counts: vec![30, 12, 6] }, parts: vec![1] },
        ];
        // the hair, not touched by any hash, still shows
        assert_eq!(left_to_game(&r, &b, &touched, Some(&layouts)), vec![1]);
    }

    #[test]
        fn a_part_stands_for_the_submesh_its_first_index_points_at() {
        let m = crate::extract::MeshSize { verts: 5796, subs: vec![[0, 60, 28], [60, 5067, 1298], [5127, 16383, 4470]] };
        assert_eq!(closest_sub(Some(&m), Some(60)), 1);
        // an edited mesh's first index lands past the game's: the submesh it falls in
        assert_eq!(closest_sub(Some(&m), Some(6000)), 2);
        assert_eq!(closest_sub(Some(&m), None), 0);
        assert_eq!(closest_sub(None, Some(60)), 0);
    }

    #[test]
    fn a_part_is_the_game_mesh_of_its_size() {
        let make = || -> HashMap<String, crate::extract::MeshSize> { [
            ("X_Weapon_01", crate::extract::MeshSize { verts: 704, subs: vec![[0, 2211, 704]] }),
            ("X_Weapon_02", crate::extract::MeshSize { verts: 5411, subs: vec![[0, 10968, 5411]] }),
            ("X_Body_1", crate::extract::MeshSize { verts: 9000, subs: vec![[0, 30000, 7000], [30000, 2211, 2000]] }),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect() };
        let sizes = make();
        assert_eq!(game_mesh_of(&sizes, 10968, 5411), Some(("X_Weapon_02", 0)));
        // the whole buffer's vertices count too
        assert_eq!(game_mesh_of(&sizes, 2211, 9000), Some(("X_Body_1", 1)));
        // a remade part matches nothing; two that fit say nothing
        assert_eq!(game_mesh_of(&sizes, 10968, 5000), None);
        assert_eq!(game_mesh_of(&sizes, 2211, 704), Some(("X_Weapon_01", 0)));
        let mut two = make();
        two.insert("X_Weapon_03".into(), crate::extract::MeshSize { verts: 704, subs: vec![[0, 2211, 704]] });
        assert_eq!(game_mesh_of(&two, 2211, 704), None);
    }

    #[test]
    fn game_textures_by_material_then_by_name() {
        let mat = |n: &str, lm: &str| crate::material::Mat { name: n.into(), shader: "standard".into(), light_map: Some(lm.into()), ..Default::default() };
        let set = crate::material::Set { mats: vec![mat("MAT_X_Body_1", "X_Body_Map1_M"), mat("MAT_X_Body_2", "X_Body_Map2_M"), mat("MAT_X_Hair_T", "X_Hair_M")] };
        let have: Vec<String> = ["X_Body_Map1_D", "X_Body_Map1_M", "X_Body_Map2_D", "X_Hair_D", "X_Hair_M", "X_Weapon_D", "X_Face_D", "X_Cosmic_Body_Map1_D"].iter().map(|s| s.to_string()).collect();
        let t = |m: &str, slot: u32| textures_for(m, slot, Some(&set), &have);
        assert_eq!(t("X_Body_2", 0).1.as_deref(), Some("X_Body_Map2_D"));
        assert_eq!(t("X_Body_2", 0).0.map(|m| m.name.as_str()), Some("MAT_X_Body_2"));
        // no MAT_X_Hair: the hair map by its name; its second submesh is MAT_X_Hair_T
        assert_eq!(t("X_Hair", 0).1.as_deref(), Some("X_Hair_D"));
        assert_eq!(t("X_Hair", 1).0.map(|m| m.name.as_str()), Some("MAT_X_Hair_T"));
        // a body part with no material of its own: a body map, never the weapon's, the face's or an outfit's
        assert_eq!(t("X_Body_5", 0).1.as_deref(), Some("X_Body_Map1_D"));
        assert!(!body_mesh("X_Face") && !body_mesh("X_HairShadow") && !body_mesh("X_Weapon01") && !body_mesh("X_Eyebrow") && body_mesh("X_Body_T"));
        assert!(!body_mesh("Unagi_PET"));
    }

    /// A weapon-only mod: its blade, lying across under the floor in a space of its own, stands upright on the floor
    /// beside the character, held still; a mod that also dresses the body keeps its pieces where they are.
    #[test]
    fn an_outfits_resized_bone_keeps_its_rest_under_the_agents_clips() {
        let bone = |name: &str, parent: i32, t: [f32; 3]| Bone { name: name.into(), hash: huss_core::hash::elf(name), parent, t, r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] };
        let mut chest = bone("Skn_L_Chest_Cj_01", 0, [-10.0, -52.0, -2.0]);
        chest.s = [0.39, 0.39, 0.39];
        let r = GameRig { bones: vec![bone("Bip001", -1, [0.0; 3]), chest, bone("Bip001 Spine", 0, [1.0, 0.0, 0.0])], meshes: Vec::new(), paths: HashMap::new() };
        let key = |h: u32| Track { bone_hash: h, t: Keys { times: vec![0.0], values: vec![[1.17, 0.0, 0.0]] }, r: Keys::default(), s: Keys { times: vec![0.0], values: vec![[1.0; 3]] } };
        let mut clips = vec![Clip { name: "Idle".into(), duration: 1.0, tracks: vec![key(r.bones[1].hash), key(r.bones[2].hash)], ..Default::default() }];
        keep_resized_bones(&mut clips, &r);
        // the resized bone: its rest; a bone at its usual size: the clip's key
        assert!(clips[0].tracks[0].t.is_empty() && clips[0].tracks[0].s.is_empty());
        assert_eq!(clips[0].tracks[1].t.values, vec![[1.17, 0.0, 0.0]]);
    }

    #[test]
    fn a_loose_weapon_stands_beside_the_character() {
        let column: Vec<[f32; 3]> = (0..=100).flat_map(|y| [[-10.0, y as f32, 0.0], [10.0, y as f32, 0.0]]).collect();
        let rig = GameRig {
            bones: vec![huss_core::model::Bone { name: "Bip001".into(), parent: -1, r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3], ..Default::default() }],
            meshes: vec![RigMesh { name: "X_Body".into(), positions: column.clone(), ..Default::default() }],
            paths: HashMap::new(),
        };
        let build = |pieces: &[Vec<[f32; 3]>]| {
            let mut b = crate::mesh::Builder::new("t");
            for (g, ps) in pieces.iter().enumerate() {
                let start = b.model.positions.len() as u32;
                b.model.positions.extend_from_slice(ps);
                b.model.normals.extend(ps.iter().map(|_| [0.0, 0.0, 1.0]));
                b.model.joints.extend(ps.iter().map(|_| [0u16; 4]));
                b.model.weights.extend(ps.iter().map(|_| [1.0, 0.0, 0.0, 0.0]));
                b.group.extend(ps.iter().map(|_| g as u32));
                b.model.parts.push(huss_core::model::Part { name: format!("P{g}"), start_vertex: start, vertex_count: ps.len() as u32, visible: true, ..Default::default() });
            }
            b
        };
        let blade: Vec<[f32; 3]> = (0..=60).map(|x| [x as f32 - 30.0, -50.0, 0.0]).collect();
        let mut b = build(&[blade.clone()]);
        b.game_body = Some(Vec::new());
        place_loose(&mut b, &rig, u32::MAX - 1);
        let (lo, hi) = b.model.positions.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(l, h), p| ([l[0].min(p[0]), l[1].min(p[1]), l[2].min(p[2])], [h[0].max(p[0]), h[1].max(p[1]), h[2].max(p[2])]));
        assert!((hi[1] - lo[1] - 60.0).abs() < 1e-3 && hi[0] - lo[0] < 1e-3, "upright: {lo:?} {hi:?}");
        assert!(lo[1].abs() < 1e-3 && lo[0] > 10.0, "on the floor beside: {lo:?}");
        assert!(b.model.weights.iter().all(|w| w[0] == 1.0) && b.model.joints.iter().all(|j| j[0] == 0));
        // with a hair on the body too, nothing moves
        let hair: Vec<[f32; 3]> = column.iter().step_by(4).copied().collect();
        let mut b = build(&[hair, blade.clone()]);
        place_loose(&mut b, &rig, u32::MAX - 1);
        assert_eq!(b.model.positions[b.model.positions.len() - 1], blade[60]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bone(name: &str, parent: i32, t: [f32; 3]) -> Bone {
        Bone { name: name.into(), hash: huss_core::hash::elf(name), parent, t, r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] }
    }

    fn rig(meshes: Vec<RigMesh>) -> GameRig {
        let bones = (0..6).map(|i| bone(&format!("B{i}"), i as i32 - 1, [0.0, 1.0, 0.0])).collect();
        GameRig { bones, meshes, paths: HashMap::new() }
    }

    #[test]
    fn a_renderer_known_from_the_table_reads_its_own_bones() {
        // a weapon renderer the rig has no mesh of: bones B4 and B5 (by path hash) and one the rig lacks, its bind
        // poses those of a renderer standing 1 m above the root (bone world^-1 * renderer world)
        let mut r = rig(vec![RigMesh { name: "Body".into(), positions: vec![[0.0; 3]], palette: vec![0], ..Default::default() }]);
        r.paths = [(44, 4), (55, 5)].into();
        let s = ZZZ_SCALE;
        for b in &mut r.bones {
            b.t = [0.0, s, 0.0];
        }
        // B4 stands at y 5 m, B5 at 6 m: their bind poses put the renderer at y 1 m (rows of a 3x4)
        let bp = |y: f32| [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0 - y, 0.0, 0.0, 1.0, 0.0];
        let table: HashMap<String, Vec<(u32, [f32; 12])>> = [("Weapon".to_string(), vec![(44, bp(5.0)), (55, bp(6.0)), (99, bp(0.0))]), ("Body".to_string(), vec![(44, bp(5.0))])].into();
        add_table_renderers(&mut r, &table);
        // the rig's own mesh is left as it was; the weapon gets its list, the missing bone marked
        assert_eq!(r.meshes.len(), 2);
        let w = &r.meshes[1];
        assert_eq!((w.name.as_str(), w.palette.clone(), w.positions.len()), ("Weapon", vec![4, 5, u16::MAX], 0));
        // each bone puts it where the renderer stands, 1 m up
        for q in w.slots.iter().take(2) {
            assert!((q.unwrap()[13] - 1.0).abs() < 1e-6);
        }
        assert!(w.slots[2].is_none() && (w.at[13] - 1.0).abs() < 1e-6 && w.scale == 1.0 && w.from_table);
        // what it drew reads its own list though the votes found another and it was not moved
        let drawn: HashMap<u32, String> = [(0, "Weapon".to_string())].into();
        let got = drawn_by(&r, &drawn, &[0, 0], &[Some(([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0])), Some(([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]))], &[(0, 0)].into(), &[]);
        assert_eq!(got, vec![(0, 1, vec![(0, 4), (1, 5)])]);

        // a rig mesh of the renderer read without its bone list (an older rig's umbrella) takes the table's, its own
        // vertices and place kept: else what it drew had only the votes of the body bones near it overhead
        let mut r2 = rig(vec![
            RigMesh { name: "Body".into(), positions: vec![[0.0; 3]], palette: vec![0], ..Default::default() },
            RigMesh { name: "Weapon".into(), positions: vec![[0.0, 9.0, 0.0]], at: ident(), ..Default::default() },
        ]);
        r2.paths = r.paths.clone();
        r2.bones = r.bones.clone();
        add_table_renderers(&mut r2, &table);
        assert_eq!(r2.meshes.len(), 2);
        let w = &r2.meshes[1];
        assert_eq!((w.palette.clone(), w.positions.len(), w.from_table), (vec![4, 5, u16::MAX], 1, false));
        assert!(w.slots[0].is_some_and(|q| (q[13] - 1.0).abs() < 1e-6) && w.at == ident());
        assert_eq!(drawn_by(&r2, &drawn, &[0, 0], &[Some(([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0])), Some(([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]))], &HashMap::new(), &[0]), vec![(0, 1, vec![(0, 4), (1, 5)])]);
    }

    #[test]
    fn a_parts_slots_follow_the_renderers_bone_list() {
        let r = rig(vec![
            RigMesh { name: "A".into(), palette: vec![2, 3, 4], ..Default::default() },
            RigMesh { name: "B".into(), palette: vec![4, 3, 2], ..Default::default() },
        ]);
        let mut votes: HashMap<(u32, u32), HashMap<u16, f32>> = HashMap::new();
        votes.insert((0, 0), [(2, 1.0), (1, 0.3)].into());
        votes.insert((0, 1), [(3, 1.0)].into());
        // slot 2's vertices lie nearer bone 1 (a made-over body), but A's list says 4
        votes.insert((0, 2), [(1, 1.0), (4, 0.2)].into());
        // part 1 agrees with no list: its votes stand
        votes.insert((1, 0), [(5, 1.0)].into());
        votes.insert((1, 1), [(0, 1.0)].into());
        let blend = vec![Some(([0, 1, 2, 0], [0.5, 0.3, 0.2, 0.0])), Some(([2, 0, 0, 0], [1.0, 0.0, 0.0, 0.0])), Some(([0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0]))];
        let (map, renderers) = slot_bones(&r, &votes, &[0, 0, 1], &blend);
        // part 0's renderer is A; part 1 agrees with none
        assert_eq!((renderers.get(&0), renderers.get(&1)), (Some(&0), None));
        assert_eq!((map[&(0, 0)], map[&(0, 1)], map[&(0, 2)]), (2, 3, 4));
        assert_eq!((map[&(1, 0)], map[&(1, 1)]), (5, 0));
    }

    #[test]
    fn a_model_drawn_apart_starts_hidden() {
        let body = RigMesh { name: "Body".into(), positions: (0..=10).flat_map(|y| (0..=4).map(move |x| [x as f32 * 10.0 - 20.0, y as f32 * 12.0, 0.0])).collect(), ..Default::default() };
        let n = body.positions.len();
        let r = GameRig { meshes: vec![RigMesh { skin: vec![vec![(0, 1.0)]; n], ..body }], ..rig(Vec::new()) };
        let grid = Grid::new(&r);
        // 0: on the body, 1: a wing reaching far out of it, 2: well under the floor, 3: a giant around it
        let mut pos = vec![[0.0, 50.0, 0.0], [10.0, 60.0, 0.0], [20.0, 80.0, -10.0], [150.0, 90.0, -40.0], [0.0, -400.0, 0.0], [10.0, -300.0, 0.0]];
        pos.extend([[-300.0, -100.0, 0.0], [300.0, 700.0, 50.0], [0.0, 1000.0, 300.0]]);
        // 4: a board off the body, its top just under the feet, the rest deep under the floor
        pos.extend([[30.0, -20.0, 0.0], [30.0, -100.0, 0.0]]);
        let group = vec![0, 0, 1, 1, 2, 2, 3, 3, 3, 4, 4];
        let mut stray = stray_groups(&r, &grid, &pos, &group);
        stray.sort();
        assert_eq!(stray, vec![2, 3, 4]);
    }

    #[test]
    fn a_part_drawn_without_skinning_goes_whole_on_one_bone() {
        let body = RigMesh { name: "Body".into(), positions: vec![[0.0, 0.0, 0.0], [0.0, 120.0, 0.0]], ..Default::default() };
        let r = GameRig { meshes: vec![body], ..rig(Vec::new()) };
        let head: &[(u16, f32)] = &[(3, 1.0)];
        let hair: &[(u16, f32)] = &[(4, 1.0)];
        // 0: a halo on the head (one vertex on a hair bone), 1: a long unskinned piece, 2: a skinned part
        let pos = [[0.0, 110.0, 0.0], [1.0, 111.0, 0.0], [2.0, 112.0, 0.0], [0.0, 10.0, 0.0], [0.0, 115.0, 0.0], [0.0, 110.0, 0.0]];
        let skinned = Some(([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]));
        let rigid = rigid_groups(&r, &pos, &[0, 0, 0, 1, 1, 2], &[None, None, None, None, None, skinned], &[Some(head), Some(hair), Some(head), Some(hair), Some(hair), Some(hair)]);
        assert_eq!(rigid.get(&0), Some(&3));
        assert!(!rigid.contains_key(&1));
        assert!(!rigid.contains_key(&2));
    }

    #[test]
    fn a_clip_that_stands_the_agent_in_its_scene_is_brought_back_to_the_origin() {
        // (as the main menu clips do: the agent metres across and up where the menu set is)
        let mut r = rig(Vec::new());
        // the clip keys the biped under a root it leaves where it is
        r.bones = vec![
            bone("Root", -1, [0.0; 3]),
            bone("Bip001", 0, [0.0, 90.0, 0.0]),
            bone("Bip001 Pelvis", 1, [0.0; 3]),
            bone("Bip001 L Foot", 2, [10.0, -85.0, 0.0]),
            bone("Bip001 R Foot", 2, [-10.0, -85.0, 0.0]),
        ];
        let at = |x: f32, y: f32, z: f32| Track { bone_hash: r.bones[1].hash, t: Keys { times: vec![0.0, 1.0], values: vec![[x, y, z], [x + 5.0, y, z]] }, ..Default::default() };
        let mut clips = vec![
            Clip { name: "Main menu".into(), duration: 1.0, fps: 30.0, tracks: vec![at(1160.0, 3000.0, -1200.0)], ..Default::default() },
            Clip { name: "Idle".into(), duration: 1.0, fps: 30.0, tracks: vec![at(4.0, 92.0, 0.0)], ..Default::default() },
        ];
        stand_in_place(&mut clips, &r);
        let pelvis = |c: &Clip| first_frame(c, &r)[2];
        let p = pelvis(&clips[0]);
        // back over the origin, feet on the floor as at rest; the clip's own motion kept (the second key)
        assert!(p[0].abs() < 1e-3 && p[2].abs() < 1e-3 && (p[1] - 90.0).abs() < 1e-3, "{p:?}");
        let k = clips[0].track_of(r.bones[1].hash).unwrap();
        assert!((clips[0].sample(k, 1.0).t.unwrap()[0] - 5.0).abs() < 1e-3);
        // a clip near the origin is untouched; the root left at the origin stays there
        assert_eq!(pelvis(&clips[1]), [4.0, 92.0, 0.0]);
        assert_eq!(first_frame(&clips[0], &r)[0], [0.0; 3]);
    }

    #[test]
    fn the_games_face_goes_in_only_where_the_game_drew_it_as_its_face() {
        let kept: std::collections::HashSet<String> = ["Brujas_Face".to_string()].into();
        // drawn as the game's face: in
        assert!(keeps_face(Some(&kept), "Brujas_Face"));
        // a companion's face the game draws as an ordinary mesh (kept as a part), or a face the mod redrew or skipped
        assert!(!keeps_face(Some(&kept), "Brujas_Weapon_Face"));
        assert!(!keeps_face(Some(&Default::default()), "Brujas_Face"));
        // nothing known (the ini reader): every face
        assert!(keeps_face(None, "Brujas_Weapon_Face"));
    }

    #[test]
    fn a_weapon_a_clip_puts_down_away_from_the_hand_is_hidden() {
        let mut r = rig(Vec::new());
        r.bones = vec![
            bone("Bip001", -1, [0.0, 90.0, 0.0]),
            bone("Bip001 L Hand", 0, [30.0, 20.0, 0.0]),
            bone("Bip001 Prop2", 1, [2.0, 0.0, 0.0]),
            bone("Ctr_L_HandWpn_F", 2, [0.0, 0.0, 0.0]),
            bone("Bip001 R Hand", 0, [-30.0, 20.0, 0.0]),
            bone("Ctr_R_HandWpn_F", 4, [1.0, 0.0, 0.0]),
        ];
        let prop = |z: f32| Track { bone_hash: r.bones[2].hash, t: Keys { times: vec![0.0], values: vec![[2.0, 0.0, z]] }, ..Default::default() };
        let mut clips = vec![
            Clip { name: "Main menu".into(), duration: 1.0, fps: 30.0, tracks: vec![prop(160.0)], ..Default::default() },
            Clip { name: "Agent details".into(), duration: 1.0, fps: 30.0, tracks: vec![prop(3.0)], ..Default::default() },
        ];
        put_down_weapons(&mut clips, &r);
        let hidden = |c: &Clip, b: usize| c.track_of(r.bones[b].hash).and_then(|k| c.sample(k, 0.0).s).is_some_and(|s| s[0] < 0.01);
        // put down 1.6 m from its hand: its branch (from the prop bone) shrinks onto the hand; the other hand's stays
        assert!(hidden(&clips[0], 2));
        let w = first_frame(&clips[0], &r);
        assert!((0..3).all(|k| (w[3][k] - w[1][k]).abs() < 1e-2), "{:?} {:?}", w[3], w[1]);
        assert!(!hidden(&clips[0], 5));
        // held in the hand: kept
        assert!(!hidden(&clips[1], 2));
    }

    #[test]
    fn a_weapon_put_down_partway_through_a_clip_is_hidden_from_then_on() {
        // (a spear laid on the floor of the menu set a second into the clip; its bones named "Weapon")
        let mut r = rig(Vec::new());
        r.bones = vec![bone("Bip001", -1, [0.0, 90.0, 0.0]), bone("Bip001 R Hand", 0, [-30.0, 20.0, 0.0]), bone("Bip001 Prop1", 1, [0.0; 3]), bone("Skn_Weapon", 2, [0.0; 3])];
        let prop = Track { bone_hash: r.bones[2].hash, t: Keys { times: vec![0.0, 1.0, 2.0], values: vec![[0.0; 3], [0.0; 3], [0.0, -100.0, 90.0]] }, ..Default::default() };
        let mut clips = vec![Clip { name: "Main menu".into(), duration: 2.0, fps: 30.0, tracks: vec![prop], ..Default::default() }];
        put_down_weapons(&mut clips, &r);
        let c = &clips[0];
        let k = c.track_of(r.bones[2].hash).unwrap();
        let scale = |t: f32| c.sample(k, t).s.map_or(1.0, |s| s[0]);
        // in the hand at first: shown as the clip has it; down at the end: shrunk onto the hand
        assert!((scale(0.0) - 1.0).abs() < 1e-6 && (scale(1.0) - 1.0).abs() < 1e-6);
        assert!(scale(2.0) < 0.01);
        assert!(c.sample(k, 2.0).t.is_some_and(|t| t.iter().all(|v| v.abs() < 1e-6)));
    }

    #[test]
    fn what_a_clip_parks_under_the_floor_is_hidden() {
        let mut r = rig(Vec::new());
        r.bones = vec![bone("Root", -1, [0.0; 3]), bone("Bip001 Pelvis", 0, [0.0, 90.0, 0.0]), bone("Bip002", 0, [0.0, 80.0, -180.0]), bone("Bip002 Pelvis", 2, [0.0, 5.0, 0.0])];
        let park = Track { bone_hash: r.bones[2].hash, t: Keys { times: vec![0.0], values: vec![[0.0, -220.0, -180.0]] }, ..Default::default() };
        let mut clips = vec![
            Clip { name: "Idle".into(), duration: 1.0, fps: 30.0, tracks: vec![park], ..Default::default() },
            Clip { name: "Main menu".into(), duration: 1.0, fps: 30.0, ..Default::default() },
        ];
        parked_out_of_sight(&mut clips, &r);
        let hidden = |c: &Clip, b: usize| c.track_of(r.bones[b].hash).and_then(|k| c.sample(k, 0.0).s).is_some_and(|s| s[0] < 0.01);
        assert!(hidden(&clips[0], 2));
        assert!(!hidden(&clips[0], 3) && !hidden(&clips[0], 1));
        assert!(!hidden(&clips[1], 2));
    }

    #[test]
    fn what_a_clip_sends_far_off_from_the_body_is_hidden() {
        // (a main menu clip sends the weapon's own root hundreds of metres away, where the game keeps it unseen)
        let mut r = rig(Vec::new());
        r.bones = vec![bone("Root", -1, [0.0; 3]), bone("Bip001 Pelvis", 0, [0.0, 90.0, 0.0]), bone("Weapon_Root", 0, [30.0, 90.0, 0.0]), bone("Weapon_Blade", 2, [0.0, 40.0, 0.0])];
        let send = |x: f32| Track { bone_hash: r.bones[2].hash, t: Keys { times: vec![0.0], values: vec![[x, 90.0, 0.0]] }, ..Default::default() };
        let mut clips = vec![
            Clip { name: "Main menu".into(), duration: 1.0, fps: 30.0, tracks: vec![send(57000.0)], ..Default::default() },
            Clip { name: "Idle".into(), duration: 1.0, fps: 30.0, tracks: vec![send(60.0)], ..Default::default() },
        ];
        parked_out_of_sight(&mut clips, &r);
        let hidden = |c: &Clip, b: usize| c.track_of(r.bones[b].hash).and_then(|k| c.sample(k, 0.0).s).is_some_and(|s| s[0] < 0.01);
        // the branch's top shrinks (what hangs under it goes with it); the body stays
        assert!(hidden(&clips[0], 2) && !hidden(&clips[0], 3) && !hidden(&clips[0], 1));
        // held beside the body (60 units off): kept
        assert!(!hidden(&clips[1], 2));
    }

    #[test]
    fn a_staged_piece_shows_where_the_clip_brings_it_onto_the_body() {
        // a seat on a branch of its own off the root (its root bone on the floor), laid out beside her at bind; the
        // "sit" clip brings it under her (its root still on the floor, under her feet and out of the box), the "story" clip
        // leaves it beside her
        let mut r = rig(Vec::new());
        r.bones = vec![
            bone("Root", -1, [0.0; 3]),
            bone("Bip001 Pelvis", 0, [0.0, 60.0, 0.0]),
            bone("Bip001 Foot", 1, [0.0, -20.0, 0.0]),
            bone("Bip001 Head", 1, [0.0, 50.0, 0.0]),
            bone("Seat_Root", 0, [-70.0, 0.0, 0.0]),
            bone("Seat_Top", 4, [0.0, 50.0, 0.0]),
            bone("Bip001 L Hand", 1, [30.0, 0.0, 0.0]),
            bone("Bip001 R Hand", 1, [-30.0, 0.0, 0.0]),
        ];
        let positions: Vec<[f32; 3]> = (0..16).map(|i| [-70.0 + (i % 4) as f32 * 5.0, 5.0 + (i / 4) as f32 * 10.0, 0.0]).collect();
        let skin = (0..16).map(|i| vec![(if i < 8 { 4 } else { 5 }, 1.0)]).collect();
        r.meshes = vec![RigMesh { name: "Seat".into(), positions, skin, ..Default::default() }];
        let under = Track { bone_hash: r.bones[4].hash, t: Keys { times: vec![0.0], values: vec![[0.0, 0.0, 0.0]] }, ..Default::default() };
        let mut clips = vec![
            Clip { name: "sit".into(), duration: 1.0, fps: 30.0, tracks: vec![under], ..Default::default() },
            Clip { name: "story".into(), duration: 1.0, fps: 30.0, ..Default::default() },
        ];
        // she sits: her feet 20 up, the seat's root 20 under them
        clips[0].tracks.push(Track { bone_hash: r.bones[1].hash, t: Keys { times: vec![0.0], values: vec![[0.0, 70.0, 0.0]] }, ..Default::default() });
        clips[0].tracks.push(Track { bone_hash: r.bones[2].hash, t: Keys { times: vec![0.0], values: vec![[0.0, -50.0, 0.0]] }, ..Default::default() });
        clips[0].tracks.sort_by_key(|t| t.bone_hash);
        unstaged_out_of_sight(&mut clips, &r, &["Seat".into()]);
        let hidden = |c: &Clip| c.track_of(r.bones[4].hash).and_then(|k| c.sample(k, 0.0).s).is_some_and(|s| s[0] < 0.01);
        assert!(!hidden(&clips[0]));
        assert!(hidden(&clips[1]));
        // a piece nobody stages is left alone
        let mut story = vec![clips[1].clone()];
        story[0].tracks.clear();
        unstaged_out_of_sight(&mut story, &r, &[]);
        assert!(!hidden(&story[0]));
    }
    #[test]
    fn a_renderer_placed_off_the_body_is_found_against_the_common_placement() {
        // the rig's renderers lie on their backs (a quarter turn about x, as AnimeStudio's meshes come); the weapon's
        // also stands 0.73 m to the side
        let mut turn = ident();
        turn[5] = 0.0;
        turn[6] = -1.0;
        turn[9] = 1.0;
        turn[10] = 0.0;
        let mut off = turn;
        off[12] = -0.73;
        let m = |name: &str, at: M| RigMesh { name: name.into(), at, ..Default::default() };
        let r = rig(vec![m("Body", turn), m("Hair", turn), m("Weapon", off)]);
        let p = placements(&r);
        assert!(p[0].is_none() && p[1].is_none());
        let w = p[2].expect("the weapon stands apart");
        assert!((w[12] + 0.73).abs() < 1e-9 && w[13].abs() < 1e-9 && w[14].abs() < 1e-9);
        assert!((0..12).all(|i| (w[i] - ident()[i]).abs() < 1e-9));
        // all in one place: none apart
        assert!(placements(&rig(vec![m("Body", turn), m("Hair", turn)])).iter().all(|x| x.is_none()));
    }

    #[test]
    fn a_part_reads_its_slots_in_the_list_of_the_renderer_that_drew_it() {
        let r = rig(vec![RigMesh { name: "Body".into(), palette: vec![1, 2], ..Default::default() }, RigMesh { name: "Weapon".into(), palette: vec![5, 4, u16::MAX], ..Default::default() }]);
        let drawn: HashMap<u32, String> = [(0, "Weapon".to_string()), (1, "Weapon".to_string()), (2, "Body".to_string()), (3, String::new())].into();
        let one = |s: u32| Some(([s, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]));
        // group 0: slots 0, 1; group 1: slot 2 (a bone the rig lacks); group 2: voted to Body; group 3: two renderers
        let blend = vec![one(0), one(1), one(2), one(1), one(0)];
        let group = vec![0, 0, 1, 2, 3];
        let voted: HashMap<u32, usize> = [(2, 0)].into();
        let mut got = drawn_by(&r, &drawn, &group, &blend, &voted, &[0, 1, 2, 3]);
        got.sort_by_key(|x| x.0);
        assert_eq!(got, vec![(0, 1, vec![(0, 5), (1, 4)])]);
        // a part left where it was keeps its votes (a mod may skin it on bones of its own choosing)
        assert!(drawn_by(&r, &drawn, &group, &blend, &voted, &[]).is_empty());
    }

    #[test]
    fn a_part_drawn_in_its_renderers_space_is_moved_to_where_the_renderer_stands() {
        // the game's weapon lies 70 units to the side of the body in the rig; the replay holds it at the origin
        let s = ZZZ_SCALE as f64;
        let weapon: Vec<[f32; 3]> = (0..20).map(|i| [-70.0, i as f32 * 5.0, 0.0]).collect();
        let body: Vec<[f32; 3]> = (0..20).map(|i| [0.0, i as f32 * 5.0, 0.0]).collect();
        let mut at = ident();
        at[12] = -70.0 / s;
        let r = GameRig {
            meshes: vec![
                RigMesh { name: "Body".into(), skin: vec![vec![(0, 1.0)]; 20], positions: body.clone(), at: ident(), ..Default::default() },
                RigMesh { name: "Hair".into(), skin: vec![vec![(1, 1.0)]; 20], positions: body.iter().map(|p| [p[0] + 1.0, p[1], 0.0]).collect(), at: ident(), ..Default::default() },
                RigMesh { name: "Weapon".into(), skin: vec![vec![(5, 1.0)]; 20], positions: weapon.clone(), at, scale: 1.0, ..Default::default() },
            ],
            ..rig(Vec::new())
        };
        let grid = Grid::new(&r);
        let mut b = crate::mesh::Builder::new("t");
        let n0 = [0.0, 0.0, 1.0];
        let f = |h: [f32; 3]| [-h[0] / s as f32, -h[2] / s as f32, h[1] / s as f32];
        // the body as drawn (on the rig), then the weapon at the origin (as its renderer holds it)
        b.vertices(&body.iter().map(|&p| f(p)).collect::<Vec<_>>(), &vec![n0; 20], &vec![[0.0; 2]; 20], None);
        b.vertices(&body.iter().map(|&p| f(p)).collect::<Vec<_>>(), &vec![n0; 20], &vec![[0.0; 2]; 20], None);
        b.renderer.insert(0, "Body".into());
        b.renderer.insert(1, "Weapon".into());
        let moved = place_by_renderer(&mut b, &r, &grid);
        assert_eq!(moved, vec![1]);
        for v in 0..20 {
            assert!((b.model.positions[v][0] - body[v][0]).abs() < 1e-3);
            assert!((b.model.positions[20 + v][0] - weapon[v][0]).abs() < 1e-3 && (b.model.positions[20 + v][1] - weapon[v][1]).abs() < 1e-3);
        }
    }

    #[test]
    fn a_mesh_bound_away_from_its_renderer_goes_where_its_bones_carry_it() {
        // the renderer stands at the origin, but its bind pose for bone 3 says the bone sees the mesh 10 units to
        // the side (the rig took that bone's bind from another renderer): the game skins through the bind pose
        let s = ZZZ_SCALE as f64;
        let mut q = ident();
        q[12] = 10.0 / s;
        let pts: Vec<[f32; 3]> = (0..4).map(|i| [0.0, i as f32, 0.0]).collect();
        let mut m = RigMesh { name: "Weapon".into(), positions: pts.clone(), normals: vec![[0.0, 0.0, 1.0]; 4], skin: vec![vec![(3, 1.0)]; 4], at: ident(), slots: vec![Some(q)], ..Default::default() };
        let by_id: HashMap<i64, usize> = [(77, 9)].into_iter().collect();
        let index_of: HashMap<usize, usize> = [(9, 3)].into_iter().collect();
        rebind(&mut m, &[Some(77)], &by_id, &index_of);
        for (p, o) in m.positions.iter().zip(&pts) {
            assert!((p[0] - 10.0).abs() < 1e-4 && (p[1] - o[1]).abs() < 1e-4);
        }
        // one whose bones agree with its renderer stays as it is
        let mut same = RigMesh { slots: vec![Some(ident())], ..m.clone() };
        same.positions = pts.clone();
        rebind(&mut same, &[Some(77)], &by_id, &index_of);
        assert_eq!(same.positions, pts);
    }

    #[test]
    fn a_part_drawn_by_a_renderer_bound_elsewhere_follows_its_slots_bones() {
        // the renderer stands with the body, but its slot's bone carries its points 70 units to the side
        let s = ZZZ_SCALE as f64;
        let weapon: Vec<[f32; 3]> = (0..20).map(|i| [-70.0, i as f32 * 5.0, 0.0]).collect();
        let body: Vec<[f32; 3]> = (0..20).map(|i| [0.0, i as f32 * 5.0, 0.0]).collect();
        let mut q = ident();
        q[12] = -70.0 / s;
        let r = GameRig {
            meshes: vec![
                RigMesh { name: "Body".into(), skin: vec![vec![(0, 1.0)]; 20], positions: body.clone(), at: ident(), ..Default::default() },
                RigMesh { name: "Hair".into(), skin: vec![vec![(1, 1.0)]; 20], positions: body.iter().map(|p| [p[0] + 1.0, p[1], 0.0]).collect(), at: ident(), ..Default::default() },
                RigMesh { name: "Weapon".into(), skin: vec![vec![(5, 1.0)]; 20], positions: weapon.clone(), at: ident(), slots: vec![Some(q)], palette: vec![5], scale: 1.0, ..Default::default() },
            ],
            ..rig(Vec::new())
        };
        let grid = Grid::new(&r);
        let mut b = crate::mesh::Builder::new("t");
        let n0 = [0.0, 0.0, 1.0];
        let f = |h: [f32; 3]| [-h[0] / s as f32, -h[2] / s as f32, h[1] / s as f32];
        let one: Vec<crate::mesh::Blend> = vec![([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]); 20];
        b.vertices(&body.iter().map(|&p| f(p)).collect::<Vec<_>>(), &vec![n0; 20], &vec![[0.0; 2]; 20], Some(&one));
        b.vertices(&body.iter().map(|&p| f(p)).collect::<Vec<_>>(), &vec![n0; 20], &vec![[0.0; 2]; 20], Some(&one));
        b.renderer.insert(0, "Body".into());
        b.renderer.insert(1, "Weapon".into());
        assert_eq!(place_by_renderer(&mut b, &r, &grid), vec![1]);
        for v in 0..20 {
            assert!((b.model.positions[v][0] - body[v][0]).abs() < 1e-3);
            assert!((b.model.positions[20 + v][0] - weapon[v][0]).abs() < 1e-3 && (b.model.positions[20 + v][1] - weapon[v][1]).abs() < 1e-3);
        }
    }

    #[test]
    fn a_part_already_standing_on_its_renderers_mesh_is_not_moved() {
        // the replay already holds this weapon where the rig has it: moving it by the renderer's place would take it off
        let s = ZZZ_SCALE as f64;
        let weapon: Vec<[f32; 3]> = (0..20).map(|i| [-70.0, i as f32 * 5.0, 0.0]).collect();
        let body: Vec<[f32; 3]> = (0..20).map(|i| [0.0, i as f32 * 5.0, 0.0]).collect();
        let mut at = ident();
        at[12] = -70.0 / s;
        let r = GameRig {
            meshes: vec![
                RigMesh { name: "Body".into(), skin: vec![vec![(0, 1.0)]; 20], positions: body.clone(), at: ident(), ..Default::default() },
                RigMesh { name: "Hair".into(), skin: vec![vec![(1, 1.0)]; 20], positions: body.iter().map(|p| [p[0] + 1.0, p[1], 0.0]).collect(), at: ident(), ..Default::default() },
                RigMesh { name: "Weapon".into(), skin: vec![vec![(5, 1.0)]; 20], positions: weapon.clone(), at, scale: 1.0, ..Default::default() },
            ],
            ..rig(Vec::new())
        };
        let grid = Grid::new(&r);
        let mut b = crate::mesh::Builder::new("t");
        let f = |h: [f32; 3]| [-h[0] / s as f32, -h[2] / s as f32, h[1] / s as f32];
        b.vertices(&weapon.iter().map(|&p| f(p)).collect::<Vec<_>>(), &vec![[0.0, 0.0, 1.0]; 20], &vec![[0.0; 2]; 20], None);
        b.renderer.insert(0, "Weapon".into());
        assert!(place_by_renderer(&mut b, &r, &grid).is_empty());
        assert!((b.model.positions[0][0] + 70.0).abs() < 1e-3);
    }

}
