//! Compiled models (vmdl_c): skeleton, the embedded meshes of the top level of detail, bone remap tables, and
//! their glTF geometry, baked to glTF axes and metres the way Source 2 Viewer's exporter does
//! (GltfModelExporter in ValveResourceFormat, MIT).

use crate::bkv3::KV;
use crate::gltfw::Writer;
use crate::resource::Resource;
use crate::vmesh::{self, VertexBuffer};
use glam::{Quat, Vec3};
use serde_json::{json, Value};

pub const SCALE: f32 = 0.0254;
pub const ROT: Quat = Quat::from_xyzw(-0.5, -0.5, -0.5, 0.5);

pub struct Bone {
    pub name: String,
    pub parent: i32,
    pub pos: Vec3,
    pub rot: Quat,
}

pub struct Model {
    pub res: Resource,
    pub data: KV,
    /// File stem: "nurse".
    pub name: String,
    pub bones: Vec<Bone>,
}

pub fn quat_of(v: &KV) -> Quat {
    Quat::from_xyzw(v.idx(0).f32(), v.idx(1).f32(), v.idx(2).f32(), v.idx(3).f32())
}
pub fn vec3_of(v: &KV) -> Vec3 {
    Vec3::new(v.idx(0).f32(), v.idx(1).f32(), v.idx(2).f32())
}

/// A bone's rest transform with the Source to glTF conversion baked in (roots take the axis rotation).
pub fn bake(t: Vec3, r: Quat, root: bool) -> (Vec3, Quat) {
    let t = t * SCALE;
    if root {
        (ROT * t, ROT * r)
    } else {
        (t, r)
    }
}

impl Model {
    pub fn load(bytes: Vec<u8>, path: &str) -> Result<Model, String> {
        let res = Resource::parse(bytes)?;
        let data = res.kv("DATA")?;
        let name = path.rsplit('/').next().unwrap_or(path).split('.').next().unwrap_or("model").to_string();
        let sk = data.at("m_modelSkeleton");
        let names = sk.at("m_boneName").strings();
        let parents = sk.at("m_nParent").ints();
        let pos = sk.at("m_bonePosParent").arr();
        let rot = sk.at("m_boneRotParent").arr();
        let mut bones = Vec::with_capacity(names.len());
        for (i, n) in names.into_iter().enumerate() {
            bones.push(Bone {
                name: n,
                parent: parents.get(i).copied().unwrap_or(-1) as i32,
                pos: pos.get(i).map(vec3_of).unwrap_or(Vec3::ZERO),
                rot: rot.get(i).map(quat_of).unwrap_or(Quat::IDENTITY),
            });
        }
        Ok(Model { res, data, name, bones })
    }

    pub fn remap_table(&self, mesh_index: usize) -> Option<Vec<i32>> {
        let starts = self.data.at("m_remappingTableStarts").ints();
        let table = self.data.at("m_remappingTable").ints();
        if mesh_index >= starts.len() {
            return None;
        }
        let s = starts[mesh_index] as usize;
        let e = starts.get(mesh_index + 1).map(|&x| x as usize).unwrap_or(table.len());
        Some(table.get(s..e).unwrap_or(&[]).iter().map(|&x| x as i32).collect())
    }

    /// The embedded mesh entries of the lowest populated level of detail, in CTRL order.
    pub fn top_lod_meshes(&self) -> Result<Vec<KV>, String> {
        let masks = self.data.at("m_refLODGroupMasks").ints();
        let combined = masks.iter().fold(0i64, |a, &m| a | m);
        let lowest = if combined == 0 { 0 } else { combined.trailing_zeros() };
        let mut out = Vec::new();
        // animation-only models (camera pose sets) have no CTRL block and no meshes
        let Some(ctrl) = self.res.block("CTRL").map(|_| self.res.kv("CTRL")).transpose()? else {
            return Ok(out);
        };
        for m in ctrl.at("embedded_meshes").arr() {
            let m = normalize_entry(m);
            let mi = m.at("m_nMeshIndex").int() as usize;
            if mi >= masks.len() || (masks[mi] >> lowest) & 1 != 0 {
                out.push(m);
            }
        }
        if !self.data.at("m_refMeshes").arr().iter().all(|r| r.str().is_empty()) {
            // no Deadlock model ships separate .vmesh files (none in the game packages); left to Source 2 Viewer
            return Err("this model references external meshes".into());
        }
        Ok(out)
    }
}

/// An embedded mesh entry with the field names of the current layout: the older one (a binary VBIB block,
/// `vbib_block`) spells them `name`, `mesh_index` and `data_block`.
fn normalize_entry(m: &KV) -> KV {
    if m.get("m_nMeshIndex").is_some() {
        return m.clone();
    }
    let mut o = m.obj().to_vec();
    for (old, new) in [("name", "m_Name"), ("mesh_index", "m_nMeshIndex"), ("data_block", "m_nDataBlock")] {
        if let Some(v) = m.get(old) {
            o.push((new.to_string(), v.clone()));
        }
    }
    KV::Obj(o)
}

/// glTF attributes of one vertex buffer.
#[derive(Default)]
pub struct BufAttrs {
    /// (key, accessor), keys like VRF's: POSITION, NORMAL, TEXCOORD_n, COLOR_n, JOINTS_0, WEIGHTS_0.
    pub list: Vec<(String, usize)>,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
}

fn fix_unit(v: &mut [[f32; 3]]) {
    for n in v.iter_mut() {
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if (l - 1.0).abs() > 0.00674 {
            *n = [0.0, 0.0, -1.0];
        }
    }
}

fn fix_duplicate_joints(joints: &mut [u16], weights: &mut [f32], n: usize) {
    let mut i = 0;
    while i < joints.len() {
        for j in 0..n {
            if weights[i + j] == 0.0 {
                joints[i + j] = 0;
            }
        }
        for j in (0..n - 1).rev() {
            let mut k = n - 1;
            while k > j {
                if joints[i + j] == joints[i + k] {
                    for l in k..n - 1 {
                        joints[i + l] = joints[i + l + 1];
                    }
                    joints[i + n - 1] = 0;
                    weights[i + j] += weights[i + k];
                    for l in k..n - 1 {
                        weights[i + l] = weights[i + l + 1];
                    }
                    weights[i + n - 1] = 0.0;
                }
                k -= 1;
            }
        }
        i += n;
    }
}

pub fn buffer_attributes(w: &mut Writer, vb: &VertexBuffer, bone_weight_count: usize, remap: Option<&[i32]>) -> Result<BufAttrs, String> {
    let mut out = BufAttrs::default();
    if vb.count == 0 {
        return Ok(out);
    }
    let mut order: Vec<&vmesh::Field> = vb.fields.iter().collect();
    order.sort_by_key(|f| (f.index, f.offset));
    let mut counters: std::collections::HashMap<String, usize> = Default::default();
    let mut joints: Option<(Vec<u16>, usize)> = None;
    let mut weights: Option<Vec<f32>> = None;
    for f in order {
        if matches!(f.name.as_str(), "BLENDINDICES" | "BLENDWEIGHT" | "BLENDWEIGHTS") {
            if bone_weight_count > 0 {
                if let Some(remap) = remap {
                    if f.name == "BLENDINDICES" {
                        joints = Some(vb.joints(f, remap)?);
                    } else {
                        weights = Some(vb.weights(f)?);
                    }
                }
            }
            continue;
        }
        let comps = vmesh::components(f.format);
        let mut key = match f.name.as_str() {
            "TEXCOORD" if comps == 2 => "TEXCOORD".to_string(),
            "COLOR" => if f.index == 0 { "COLOR" } else { "_COLOR" }.to_string(),
            "POSITION" | "NORMAL" | "TANGENT" => f.name.clone(),
            other => format!("_{other}"),
        };
        if comps == 1 && !key.starts_with('_') {
            key = format!("_{key}");
        }
        let c = counters.entry(key.clone()).or_insert(0);
        let counter = *c;
        *c += 1;
        if f.index > 0 && key.starts_with('_') {
            continue; // application-specific: unused here
        } else if f.name == "TEXCOORD" || f.name == "COLOR" {
            key = format!("{key}_{counter}");
        }
        // packed normals are a single component, but still go out as NORMAL (with their tangents)
        if key.starts_with('_') && f.name != "NORMAL" {
            continue;
        }
        match f.name.as_str() {
            "POSITION" => {
                let mut p = vb.vec3(f)?;
                for v in p.iter_mut() {
                    let r = ROT * (Vec3::from_array(*v) * SCALE);
                    *v = r.to_array();
                }
                let a = w.floats(&p, true);
                out.list.push(("POSITION".into(), a));
                out.positions = p;
            }
            "NORMAL" => {
                let mut n = vb.normals(f)?;
                fix_unit(&mut n);
                for v in n.iter_mut() {
                    *v = (ROT * Vec3::from_array(*v)).to_array();
                }
                let a = w.floats(&n, false);
                out.list.push(("NORMAL".into(), a));
                out.normals = n;
            }
            "TANGENT" => {}
            "TEXCOORD" => {
                let uv = vb.vec2(f)?;
                let a = w.floats(&uv, false);
                out.list.push((key, a));
            }
            "COLOR" => {
                let c = vb.vec4(f)?;
                let a = if f.format == vmesh::R8G8B8A8_UNORM { w.unorm8(&c) } else { w.floats(&c, false) };
                out.list.push((key, a));
            }
            _ => {}
        }
    }
    if let Some((mut j, n)) = joints {
        let unorm = weights.is_some();
        let mut wt = weights.unwrap_or_else(|| {
            let base = 1.0 / bone_weight_count as f32;
            (0..vb.count * n).map(|i| if i % n < bone_weight_count { base } else { 0.0 }).collect()
        });
        fix_duplicate_joints(&mut j, &mut wt, n);
        // the first four of each vertex (JOINTS_0 / WEIGHTS_0); an 8-bone set's second half goes unused here
        let j4: Vec<[u16; 4]> = j.chunks_exact(n).map(|c| [c[0], c[1], c[2], c[3]]).collect();
        let w4: Vec<[f32; 4]> = wt.chunks_exact(n).map(|c| [c[0], c[1], c[2], c[3]]).collect();
        let ja = w.joints(&j4);
        out.list.push(("JOINTS_0".into(), ja));
        let wa = if unorm { w.unorm8(&w4) } else { w.floats(&w4, false) };
        out.list.push(("WEIGHTS_0".into(), wa));
        if n == 8 {
            let j8: Vec<[u16; 4]> = j.chunks_exact(8).map(|c| [c[4], c[5], c[6], c[7]]).collect();
            let w8: Vec<[f32; 4]> = wt.chunks_exact(8).map(|c| [c[4], c[5], c[6], c[7]]).collect();
            let ja = w.joints(&j8);
            out.list.push(("JOINTS_1".into(), ja));
            let wa = if unorm { w.unorm8(&w8) } else { w.floats(&w8, false) };
            out.list.push(("WEIGHTS_1".into(), wa));
        }
    }
    Ok(out)
}

pub struct DrawRef {
    pub material: String,
    /// Draw call tint in gamma space with alpha.
    pub tint: [f32; 4],
}

fn linear_to_gamma(c: f32) -> f32 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// One glTF mesh for an embedded mesh: one primitive per draw call. `material` maps a draw call to a material
/// index (and whether it is an overlay, whose positions are pushed out along the normals).
pub fn mesh_json(
    w: &mut Writer,
    model: &Model,
    entry: &KV,
    mesh_name: &str,
    material: &mut dyn FnMut(&DrawRef) -> Result<Option<(usize, bool)>, String>,
) -> Result<Option<Value>, String> {
    let mi = entry.at("m_nMeshIndex").int() as usize;
    let db = entry.at("m_nDataBlock").int() as usize;
    let block = model.res.blocks.get(db).ok_or("mesh data block index out of range")?;
    let mdat = crate::bkv3::parse(model.res.bytes_of(block))?;
    let draws: Vec<&KV> = mdat.at("m_sceneObjects").arr().iter().flat_map(|s| s.at("m_drawCalls").arr().iter()).collect();
    if draws.is_empty() {
        return Ok(None);
    }
    let (vbs, ibs) = vmesh::embedded_buffers(&model.res, entry)?;
    let bwc = mdat.at("m_skeleton").at("m_nBoneWeightCount").int().max(0) as usize;
    let remap = model.remap_table(mi);
    let bwc = if remap.is_some() { bwc } else { 0 };
    let mut attrs = Vec::with_capacity(vbs.len());
    for vb in &vbs {
        attrs.push(buffer_attributes(w, vb, bwc, remap.as_deref())?);
    }
    let mut overlay_pos: std::collections::HashMap<usize, usize> = Default::default();
    let mut prims = Vec::new();
    for dc in draws {
        let mat_path = dc.at("m_material").str().to_string();
        let mut tint = [1.0f32; 4];
        if let Some(t) = dc.get("m_vTintColor") {
            for k in 0..3 {
                tint[k] = linear_to_gamma(t.idx(k).f32());
            }
            if let Some(a) = dc.get("m_flAlpha") {
                tint[3] = a.f32();
            }
        }
        let mat = material(&DrawRef { material: mat_path, tint })?;
        let is_overlay = mat.is_some_and(|m| m.1);
        let mut a = serde_json::Map::new();
        let (mut tc, mut cc) = (0, 0);
        let mut pos_vb = None;
        for vbi in dc.at("m_vertexBuffers").arr() {
            let vbi = vbi.at("m_hBuffer").int() as usize;
            let at = attrs.get(vbi).ok_or("draw call vertex buffer out of range")?;
            for (k, acc) in &at.list {
                let key = if k.starts_with("TEXCOORD_") {
                    tc += 1;
                    format!("TEXCOORD_{}", tc - 1)
                } else if k.starts_with("COLOR_") {
                    cc += 1;
                    format!("COLOR_{}", cc - 1)
                } else {
                    k.clone()
                };
                if key == "POSITION" {
                    pos_vb = Some(vbi);
                }
                a.insert(key, json!(acc));
            }
        }
        if is_overlay {
            if let Some(vbi) = pos_vb {
                let at = &attrs[vbi];
                if !at.normals.is_empty() {
                    let acc = match overlay_pos.get(&vbi) {
                        Some(&x) => x,
                        None => {
                            let p: Vec<[f32; 3]> = at.positions.iter().zip(&at.normals).map(|(p, n)| [p[0] + n[0] * 0.01, p[1] + n[1] * 0.01, p[2] + n[2] * 0.01]).collect();
                            let x = w.floats(&p, true);
                            overlay_pos.insert(vbi, x);
                            x
                        }
                    };
                    a.insert("POSITION".into(), json!(acc));
                }
            }
        }
        let ib = ibs.get(dc.at("m_indexBuffer").at("m_hBuffer").int() as usize).ok_or("draw call index buffer out of range")?;
        let base = dc.at("m_nBaseVertex").int();
        let start = dc.at("m_nStartIndex").int() as usize;
        let count = dc.at("m_nIndexCount").int() as usize;
        let ix: Vec<u32> = ib.indices.get(start..start + count).ok_or("draw call indices out of range")?.iter().map(|&i| (i as i64 + base) as u32).collect();
        let prim_type = dc.at("m_nPrimitiveType");
        if !matches!(prim_type, KV::Str(s) if s == "RENDER_PRIM_TRIANGLES") && !matches!(prim_type, KV::Int(5) | KV::UInt(5)) {
            if let KV::Str(s) = prim_type {
                return Err(format!("primitive type {s} is not supported"));
            }
        }
        let ia = w.indices(&ix);
        let mut p = json!({ "attributes": Value::Object(a), "indices": ia });
        if let Some((m, _)) = mat {
            p["material"] = json!(m);
        }
        prims.push(p);
    }
    Ok(Some(json!({ "name": mesh_name, "primitives": prims, "extras": {} })))
}
