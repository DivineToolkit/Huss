//! A map's geometry as one .glb with PNG textures beside it, the way Source 2 Viewer exports a map (vmap_c) to
//! glTF (GltfModelExporter.World / Mesh / Material, ValveResourceFormat, MIT): every world node's scene objects and
//! aggregate fragments, then the entities with models, each placed with its transform, tint and skin. Tool
//! materials are left out.
//!
//! map_scene.rs reads node transforms, POSITION / NORMAL / TEXCOORD_n / COLOR_0, the indices and the materials; this
//! writes those. Not written (unused by the app): tangents, skins, joints and animations, morph targets, the sun as a
//! KHR light, the physics .glb. A skinned model is placed like a static one at its bind pose.

use crate::bkv3::{self, KV};
use crate::gltfw::Writer;
use crate::mapmat::{MatRef, Materials};
use crate::resource::Resource;
use crate::vmdl::{ROT, SCALE};
use crate::vmesh::{IndexBuffer, VertexBuffer};
use crate::vpkfs::Loader;
use glam::{Mat4, Vec3, Vec4};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// One mesh's draw calls and buffers.
struct MeshSrc {
    data: KV,
    vbs: Vec<VertexBuffer>,
    ibs: Vec<IndexBuffer>,
}

impl MeshSrc {
    fn draws(&self) -> Vec<&KV> {
        self.data.at("m_sceneObjects").arr().iter().flat_map(|s| s.at("m_drawCalls").arr().iter()).collect()
    }
}

struct ModelInfo {
    data: KV,
    /// (mesh index, node name, mesh) of the lowest populated level of detail: embedded, then referenced.
    meshes: Vec<(usize, String, Arc<MeshSrc>)>,
    /// All embedded meshes and referenced ones regardless of level (aggregates use the single one).
    any_mesh: Option<Arc<MeshSrc>>,
}

fn is_kv3(b: &[u8]) -> bool {
    b.len() >= 4 && (b[1..4] == *b"3VK" || b[..4] == *b"<!--")
}

/// Buffers of a block: binary VBIB / MBUF, or a KV3 one (m_vertexBuffers / m_indexBuffers).
fn block_buffers(res: &Resource, index: usize) -> Result<(Vec<VertexBuffer>, Vec<IndexBuffer>), String> {
    let b = res.blocks.get(index).ok_or("mesh buffer block index out of range")?;
    let bytes = res.bytes_of(b);
    if is_kv3(bytes) {
        let kv = bkv3::parse(bytes)?;
        return crate::vmesh::embedded_buffers(res, &kv);
    }
    crate::vbib::read(bytes)
}

fn lod_lowest(masks: &[i64]) -> u32 {
    let combined = masks.iter().fold(0i64, |a, &m| a | m);
    if combined == 0 {
        0
    } else {
        combined.trailing_zeros()
    }
}

fn in_level(masks: &[i64], mesh: usize, level: u32) -> bool {
    mesh >= masks.len() || (masks[mesh] >> level) & 1 != 0
}

/// Game paths as the packages store them.
fn norm(p: &str) -> String {
    p.replace('\\', "/").to_lowercase()
}

fn stem(p: &str) -> String {
    let f = p.rsplit(['/', '\\']).next().unwrap_or(p);
    f.rsplit_once('.').map(|x| x.0).unwrap_or(f).to_string()
}

fn linear_to_gamma(c: f32) -> f32 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// A 3x4 row-major transform (three rows of x y z translation) as a column-vector matrix.
fn rows_3x4(r: [[f32; 4]; 3]) -> Mat4 {
    Mat4::from_cols(
        Vec4::new(r[0][0], r[1][0], r[2][0], 0.0),
        Vec4::new(r[0][1], r[1][1], r[2][1], 0.0),
        Vec4::new(r[0][2], r[1][2], r[2][2], 0.0),
        Vec4::new(r[0][3], r[1][3], r[2][3], 1.0),
    )
}

/// Source units / axes to glTF (the geometry is converted when written).
fn source_to_gltf() -> Mat4 {
    Mat4::from_quat(ROT) * Mat4::from_scale(Vec3::splat(SCALE))
}

/// VRF GetPlacementTransform: the Source placement conjugated by the conversion baked into the geometry.
fn placement(t: Mat4) -> Mat4 {
    let s2g = source_to_gltf();
    s2g * t * s2g.inverse()
}

/// One glTF attribute of a vertex buffer.
struct Attr {
    key: String,
    accessor: usize,
    /// The vertex field's semantic (upper case name, index).
    semantic: (String, i64),
    /// Two-component coordinates, kept for the lightmap-scaled copy.
    uv: Option<Vec<[f32; 2]>>,
    scaled: Option<usize>,
}

/// glTF attribute accessors of one vertex buffer (written once per mesh / aggregate), keyed like VRF's
/// CreateVertexBufferAttributes (no blend indices / weights: nothing is skinned here).
struct Attrs {
    list: Vec<Attr>,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
}

fn fix_unit(v: &mut [[f32; 3]]) {
    for n in v.iter_mut() {
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if (l - 1.0).abs() > 0.00674 {
            *n = [0.0, 0.0, -1.0];
        }
    }
}

fn attrs_of(w: &mut Writer, vbs: &[VertexBuffer]) -> Result<Vec<Attrs>, String> {
    let mut out = Vec::with_capacity(vbs.len());
    for vb in vbs {
        let mut at = Attrs { list: Vec::new(), positions: Vec::new(), normals: Vec::new() };
        if vb.count == 0 {
            out.push(at);
            continue;
        }
        let mut order: Vec<&crate::vmesh::Field> = vb.fields.iter().collect();
        order.sort_by_key(|f| (f.index, f.offset));
        let mut counters: HashMap<String, usize> = HashMap::new();
        for f in order {
            if matches!(f.name.as_str(), "BLENDINDICES" | "BLENDWEIGHT" | "BLENDWEIGHTS") {
                continue;
            }
            let comps = crate::vmesh::components(f.format);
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
                continue;
            } else if f.name == "TEXCOORD" || f.name == "COLOR" {
                key = format!("{key}_{counter}");
            }
            if key.starts_with('_') && f.name != "NORMAL" {
                continue;
            }
            let semantic = (f.name.clone(), f.index as i64);
            match f.name.as_str() {
                "POSITION" => {
                    let mut p = vb.vec3(f)?;
                    for v in p.iter_mut() {
                        *v = (ROT * (Vec3::from_array(*v) * SCALE)).to_array();
                    }
                    let a = w.floats(&p, true);
                    at.list.push(Attr { key: "POSITION".into(), accessor: a, semantic, uv: None, scaled: None });
                    at.positions = p;
                }
                "NORMAL" => {
                    let mut n = vb.normals(f)?;
                    fix_unit(&mut n);
                    for v in n.iter_mut() {
                        *v = (ROT * Vec3::from_array(*v)).to_array();
                    }
                    let a = w.floats(&n, false);
                    at.list.push(Attr { key: "NORMAL".into(), accessor: a, semantic, uv: None, scaled: None });
                    at.normals = n;
                }
                "TEXCOORD" => {
                    let uv = vb.vec2(f)?;
                    let a = w.floats(&uv, false);
                    at.list.push(Attr { key, accessor: a, semantic, uv: Some(uv), scaled: None });
                }
                "COLOR" => {
                    let c = vb.vec4(f)?;
                    let a = if f.format == crate::vmesh::R8G8B8A8_UNORM { w.unorm8(&c) } else { w.floats(&c, false) };
                    at.list.push(Attr { key, accessor: a, semantic, uv: None, scaled: None });
                }
                _ => {}
            }
        }
        out.push(at);
    }
    Ok(out)
}

/// The skin's material table (default group material -> the named group's), None for the default skin.
fn skin_table(model: &KV, skin: Option<&str>) -> Option<HashMap<String, String>> {
    let skin = skin?;
    let groups = model.at("m_materialGroups").arr();
    let i = groups.iter().position(|g| g.at("m_name").str() == skin)?;
    if i == 0 {
        return None;
    }
    let base = groups[0].at("m_materials").strings();
    let other = groups[i].at("m_materials").strings();
    Some(base.into_iter().zip(other).collect())
}

fn skin_name(s: &str) -> Option<&str> {
    match s {
        "" | "0" | "default" => None,
        s => Some(s),
    }
}

#[derive(Clone)]
struct Override {
    sub: i64,
    draw: i64,
    material: String,
}

pub struct Stats {
    pub nodes: usize,
    pub meshes: usize,
    pub materials: usize,
    pub images: usize,
    pub skipped: Vec<String>,
}

struct Ex<'a> {
    loader: &'a Loader,
    w: Writer,
    mats: Materials<'a>,
    nodes: Vec<Value>,
    meshes: Vec<Value>,
    /// (name, tint) -> glTF mesh (None: nothing drawn)
    mesh_by: HashMap<(String, [u32; 4]), Option<usize>>,
    models: HashMap<String, Option<Arc<ModelInfo>>>,
    lightmap_scale: [f32; 2],
    skipped: Vec<String>,
}

impl<'a> Ex<'a> {
    fn model(&mut self, path: &str) -> Option<Arc<ModelInfo>> {
        let path = norm(path);
        if let Some(m) = self.models.get(&path) {
            return m.clone();
        }
        let m = match self.load_model(&path) {
            Ok(m) => Some(Arc::new(m)),
            Err(e) => {
                self.skipped.push(format!("{path}: {e}"));
                None
            }
        };
        self.models.insert(path, m.clone());
        m
    }

    fn load_model(&mut self, path: &str) -> Result<ModelInfo, String> {
        let bytes = self.loader.read_compiled(path).ok_or("not found")?;
        let res = Resource::parse(bytes)?;
        let data = res.kv("DATA")?;
        let masks = data.at("m_refLODGroupMasks").ints();
        let lowest = lod_lowest(&masks);
        let name = stem(path);
        let mut meshes = Vec::new();
        let mut all: Vec<Arc<MeshSrc>> = Vec::new();
        if let Ok(ctrl) = res.kv("CTRL") {
            for e in ctrl.at("embedded_meshes").arr() {
                let (mi, db, mname) = if e.get("vbib_block").is_some() {
                    (e.at("mesh_index").int() as usize, e.at("data_block").int() as usize, e.at("name").str().to_string())
                } else {
                    (e.at("m_nMeshIndex").int() as usize, e.at("m_nDataBlock").int() as usize, e.at("m_Name").str().to_string())
                };
                let block = res.blocks.get(db).ok_or("mesh data block index out of range")?;
                let mdat = bkv3::parse(res.bytes_of(block))?;
                let (vbs, ibs) = if let Some(vb) = e.get("vbib_block") { block_buffers(&res, vb.int() as usize)? } else { crate::vmesh::embedded_buffers(&res, e)? };
                let src = Arc::new(MeshSrc { data: mdat, vbs, ibs });
                all.push(src.clone());
                if in_level(&masks, mi, lowest) {
                    meshes.push((mi, format!("{name}.{mname}"), src));
                }
            }
        }
        for (mi, r) in data.at("m_refMeshes").arr().iter().enumerate() {
            let r = r.str();
            if r.is_empty() || !in_level(&masks, mi, lowest) {
                continue;
            }
            let Some(b) = self.loader.read_compiled(&norm(r)) else {
                continue;
            };
            let mres = Resource::parse(b)?;
            let mdat = mres.kv("DATA")?;
            let vbi = ["VBIB", "MBUF"].iter().find_map(|k| mres.blocks.iter().position(|b| &b.kind == k.as_bytes())).ok_or("referenced mesh has no buffers")?;
            let (vbs, ibs) = block_buffers(&mres, vbi)?;
            let src = Arc::new(MeshSrc { data: mdat, vbs, ibs });
            all.push(src.clone());
            meshes.push((mi, stem(r), src));
        }
        let any_mesh = if all.len() == 1 { all.pop() } else { None };
        Ok(ModelInfo { data, meshes, any_mesh })
    }

    fn material_path(dc: &KV, mesh_index: usize, draw_index: usize, skin: Option<&HashMap<String, String>>, overrides: &[Override]) -> String {
        if let Some(o) = overrides.iter().find(|o| (o.sub == mesh_index as i64 || o.sub < 0) && (o.draw == draw_index as i64 || o.draw < 0)) {
            return o.material.clone();
        }
        let own = dc.at("m_material").str();
        if let Some(t) = skin {
            if let Some(m) = t.get(own) {
                return m.clone();
            }
        }
        own.to_string()
    }

    /// The draw call's material with its tint (parent tint times the draw call's own, in gamma space).
    fn draw_material(&mut self, dc: &KV, path: &str, parent: [f32; 4]) -> Option<MatRef> {
        let mut tint = parent;
        if let Some(t) = dc.get("m_vTintColor") {
            for k in 0..3 {
                tint[k] *= linear_to_gamma(t.idx(k).f32());
            }
            if let Some(a) = dc.get("m_flAlpha") {
                tint[3] *= a.f32();
            }
        }
        self.mats.material(path, tint)
    }

    /// One primitive for a draw call.
    fn primitive(&mut self, dc: &KV, mpath: &str, src: &MeshSrc, attrs: &mut [Attrs], overlay_cache: &mut HashMap<usize, usize>, mat: Option<MatRef>) -> Result<Value, String> {
        // lightmap coordinates take the world's lightmap UV scale (VRF GetScaledLightmapUvAccessor): the draw calls
        // with baked lightmaps, the inputs the material's shader reads as vLightmapUV
        let lm_inputs: Vec<(String, i64)> = if self.lightmap_scale != [1.0, 1.0] && dc.at("m_bHasBakedLightingFromLightMap").bool() {
            self.mats.vmat(mpath).map(|v| v.lightmap_inputs.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut a = serde_json::Map::new();
        let (mut tc, mut cc) = (0, 0);
        let mut pos_vb = None;
        for vbi in dc.at("m_vertexBuffers").arr() {
            let vbi = vbi.at("m_hBuffer").int() as usize;
            let at = attrs.get_mut(vbi).ok_or("draw call vertex buffer out of range")?;
            for e in at.list.iter_mut() {
                let k = &e.key;
                let mut acc = e.accessor;
                if e.uv.is_some() && lm_inputs.contains(&e.semantic) {
                    acc = match e.scaled {
                        Some(x) => x,
                        None => {
                            let sc = self.lightmap_scale;
                            let uv: Vec<[f32; 2]> = e.uv.as_ref().unwrap().iter().map(|p| [p[0] * sc[0], p[1] * sc[1]]).collect();
                            let x = self.w.floats(&uv, false);
                            e.scaled = Some(x);
                            x
                        }
                    };
                }
                let key = if k.starts_with("TEXCOORD_") {
                    tc += 1;
                    format!("TEXCOORD_{}", tc - 1)
                } else if k.starts_with("COLOR_") {
                    cc += 1;
                    if mat.is_some_and(|m| m.color_is_data) {
                        format!("_COLOR_{}", cc - 1)
                    } else {
                        format!("COLOR_{}", cc - 1)
                    }
                } else {
                    k.clone()
                };
                if key == "POSITION" {
                    pos_vb = Some(vbi);
                }
                a.insert(key, json!(acc));
            }
        }
        if mat.is_some_and(|m| m.overlay) {
            if let Some(vbi) = pos_vb {
                let at = &attrs[vbi];
                if !at.normals.is_empty() {
                    let acc = match overlay_cache.get(&vbi) {
                        Some(&x) => x,
                        None => {
                            let p: Vec<[f32; 3]> = at.positions.iter().zip(&at.normals).map(|(p, n)| [p[0] + n[0] * 0.01, p[1] + n[1] * 0.01, p[2] + n[2] * 0.01]).collect();
                            let x = self.w.floats(&p, true);
                            overlay_cache.insert(vbi, x);
                            x
                        }
                    };
                    a.insert("POSITION".into(), json!(acc));
                }
            }
        }
        let ib = src.ibs.get(dc.at("m_indexBuffer").at("m_hBuffer").int() as usize).ok_or("draw call index buffer out of range")?;
        let base = dc.at("m_nBaseVertex").int();
        let start = dc.at("m_nStartIndex").int() as usize;
        let count = dc.at("m_nIndexCount").int() as usize;
        let ix: Vec<u32> = ib.indices.get(start..start + count).ok_or("draw call indices out of range")?.iter().map(|&i| (i as i64 + base) as u32).collect();
        let pt = dc.at("m_nPrimitiveType");
        if !(matches!(pt, KV::Str(s) if s == "RENDER_PRIM_TRIANGLES") || matches!(pt, KV::Int(5) | KV::UInt(5))) {
            return Err("only triangle lists are supported".into());
        }
        let ia = self.w.indices(&ix);
        let mut p = json!({ "attributes": Value::Object(a), "indices": ia });
        if let Some(m) = mat {
            p["material"] = json!(m.index);
        }
        Ok(p)
    }

    /// The glTF mesh for a model mesh with a tint (shared between nodes with the same name and tint).
    fn mesh(&mut self, name: &str, mi: usize, src: &MeshSrc, tint: [f32; 4], skin: Option<&HashMap<String, String>>, overrides: &[Override]) -> Result<Option<usize>, String> {
        let key = (name.to_string(), tint.map(f32::to_bits));
        if let Some(m) = self.mesh_by.get(&key) {
            return Ok(*m);
        }
        let draws = src.draws();
        let paths: Vec<String> = draws.iter().enumerate().map(|(i, dc)| Self::material_path(dc, mi, i, skin, overrides)).collect();
        let kept: Vec<usize> = (0..draws.len()).filter(|&i| !self.mats.is_tools(&paths[i])).collect();
        let got = if kept.is_empty() {
            None
        } else {
            let mut attrs = attrs_of(&mut self.w, &src.vbs)?;
            let mut cache = HashMap::new();
            let mut prims = Vec::with_capacity(kept.len());
            for i in kept {
                let mat = self.draw_material(draws[i], &paths[i], tint);
                prims.push(self.primitive(draws[i], &paths[i], src, &mut attrs, &mut cache, mat)?);
            }
            self.meshes.push(json!({ "name": name, "primitives": prims, "extras": {} }));
            Some(self.meshes.len() - 1)
        };
        self.mesh_by.insert(key, got);
        Ok(got)
    }

    fn node(&mut self, name: &str, mesh: usize, m: Mat4) {
        let mut n = json!({ "name": name, "mesh": mesh });
        if m != Mat4::IDENTITY {
            n["matrix"] = json!(m.to_cols_array());
        }
        self.nodes.push(n);
    }

    /// VRF LoadModel without skeletons / animations: a node per mesh of the lowest level of detail.
    fn place_model(&mut self, path: &str, t: Mat4, tint: [f32; 4], skin: Option<&str>, overrides: &[Override]) -> Result<(), String> {
        let Some(model) = self.model(path) else {
            return Ok(());
        };
        let table = skin_table(&model.data, skin);
        let m = placement(t);
        for (mi, mname, src) in &model.meshes {
            let mut name = mname.clone();
            if table.is_some() {
                name = format!("{name}.{}", skin.unwrap_or(""));
            }
            if !overrides.is_empty() {
                let mut parts = vec![name.clone()];
                for o in overrides.iter().filter(|o| !o.material.is_empty() && (o.sub < 0 || o.sub == *mi as i64)) {
                    parts.push(if o.sub < 0 { stem(&o.material) } else { format!("{}@{}", stem(&o.material), o.draw) });
                }
                name = parts.join(".");
            }
            if let Some(mesh) = self.mesh(&name, *mi, src, tint, table.as_ref(), overrides)? {
                self.node(&name, mesh, m);
            }
        }
        Ok(())
    }

    /// VRF AggregateCreateFragments: one node per fragment (a draw call of the aggregate's single mesh).
    fn aggregate(&mut self, obj: &KV) -> Result<(), String> {
        let path = obj.at("m_renderableModel").str();
        if path.is_empty() {
            return Ok(());
        }
        let Some(model) = self.model(path) else {
            return Ok(());
        };
        let name = stem(path);
        let frags = obj.at("m_aggregateMeshes").arr();
        let Some(src) = model.any_mesh.clone().filter(|_| frags.first().is_none_or(|f| f.get("m_nDrawCallIndex").is_some())) else {
            return self.place_model(path, Mat4::IDENTITY, [1.0; 4], None, &[]);
        };
        let draws = src.draws();
        let transforms = obj.at("m_fragmentTransforms").arr();
        let mut combined: HashMap<i64, i64> = HashMap::new();
        for f in frags {
            *combined.entry(f.get("m_nLODSetupIndex").map(|v| v.int()).unwrap_or(-1)).or_insert(0) |= f.at("m_nLODGroupMask").int();
        }
        let mut attrs = attrs_of(&mut self.w, &src.vbs)?;
        let mut cache = HashMap::new();
        let mut ti = 0;
        for (k, f) in frags.iter().enumerate() {
            let mname = format!("{name}_fragment{}", k + 1);
            let mut t = Mat4::IDENTITY;
            if f.at("m_bHasTransform").bool() {
                let tr = transforms.get(ti).ok_or("fragment transform out of range")?;
                ti += 1;
                let v = tr.floats();
                if v.len() < 12 {
                    return Err("fragment transform is cut short".into());
                }
                t = rows_3x4([[v[0], v[1], v[2], v[3]], [v[4], v[5], v[6], v[7]], [v[8], v[9], v[10], v[11]]]);
                if t.determinant() == 0.0 {
                    continue;
                }
            }
            let mask = f.at("m_nLODGroupMask").int();
            let c = combined[&f.get("m_nLODSetupIndex").map(|v| v.int()).unwrap_or(-1)];
            if !(mask == 0 || (mask >> lod_lowest(&[c])) & 1 != 0) {
                continue;
            }
            let Some(dc) = draws.get(f.at("m_nDrawCallIndex").int() as usize).copied() else {
                continue;
            };
            let mpath = dc.at("m_material").str().to_string();
            if self.mats.is_tools(&mpath) {
                continue;
            }
            let mut tint = [1.0f32; 4];
            if let Some(c) = f.get("m_vTintColor") {
                tint = [c.idx(0).f32() / 255.0, c.idx(1).f32() / 255.0, c.idx(2).f32() / 255.0, 1.0];
            }
            let mat = self.draw_material(dc, &mpath, tint);
            let p = self.primitive(dc, &mpath, &src, &mut attrs, &mut cache, mat)?;
            self.meshes.push(json!({ "name": mname, "primitives": [p], "extras": {} }));
            let mi = self.meshes.len() - 1;
            self.node(&mname, mi, placement(t));
        }
        Ok(())
    }

    fn world_node(&mut self, node: &KV) -> Result<(), String> {
        let mut overrides: HashMap<i64, Vec<Override>> = HashMap::new();
        for o in node.at("m_materialOverrides").arr() {
            let sub = o.at("m_nSubSceneObject").i64().unwrap_or(0);
            let draw = o.at("m_nDrawCallIndex").i64().unwrap_or(0);
            // a whole-model override has no sub object / draw call (all bits set)
            let fix = |v: i64| {
                if v == u32::MAX as i64 || v == -1 {
                    -1
                } else {
                    v
                }
            };
            overrides.entry(o.at("m_nSceneObjectIndex").int()).or_default().push(Override { sub: fix(sub), draw: fix(draw), material: norm(o.at("m_pMaterial").str()) });
        }
        for (i, obj) in node.at("m_sceneObjects").arr().iter().enumerate() {
            let path = obj.at("m_renderableModel").str();
            if path.is_empty() {
                continue;
            }
            let rows = obj.at("m_vTransform").arr();
            let row = |k: usize| -> [f32; 4] { [0, 1, 2, 3].map(|j| rows.get(k).map(|r| r.idx(j).f32()).unwrap_or(0.0)) };
            let t = rows_3x4([row(0), row(1), row(2)]);
            let tc = obj.at("m_vTintColor");
            let mut tint = [0, 1, 2, 3].map(|j| tc.idx(j).f32());
            if tint == [0.0; 4] {
                tint = [1.0; 4];
            }
            let ov = overrides.get(&(i as i64)).cloned().unwrap_or_default();
            self.place_model(path, t, tint, skin_name(obj.at("m_skin").str()), &ov)?;
        }
        for obj in node.at("m_aggregateSceneObjects").arr() {
            self.aggregate(obj)?;
        }
        Ok(())
    }

    fn entities(&mut self, lump: &str) -> Result<(), String> {
        let Some(b) = self.loader.read_compiled(&norm(lump)) else {
            return Ok(());
        };
        let res = Resource::parse(b)?;
        let data = res.kv("DATA")?;
        for e in data.at("m_entityKeyValues").arr() {
            let v = e.at("keyValues3Data").at("values");
            if v.is_null() {
                continue;
            }
            let model = v.at("model").str();
            if model.is_empty() || v.at("classname").str() == "csgo_player_previewmodel" {
                continue;
            }
            let t = entity_transform(v);
            let tint = render_tint(v);
            self.place_model(model, t, tint, skin_name(&value_text(v.at("skin"))), &[])?;
        }
        for child in data.at("m_childLumps").arr() {
            self.entities(child.str())?;
        }
        Ok(())
    }
}

/// An entity value as text (strings stay, numbers and vectors are spelled out).
fn value_text(v: &KV) -> String {
    match v {
        KV::Str(s) => s.clone(),
        KV::Int(_) | KV::UInt(_) => v.int().to_string(),
        KV::Double(d) => d.to_string(),
        _ => String::new(),
    }
}

/// A vector key: "x y z" text or a number array.
fn vec3_key(v: &KV, d: Vec3) -> Vec3 {
    match v {
        KV::Str(s) => {
            let n: Vec<f32> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if n.len() >= 3 {
                Vec3::new(n[0], n[1], n[2])
            } else {
                d
            }
        }
        KV::Arr(a) if a.len() >= 3 => Vec3::new(a[0].f32(), a[1].f32(), a[2].f32()),
        _ => d,
    }
}

/// EntityTransformHelper.ToTransformationMatrix: scale, then roll (x), pitch (y), yaw (z), then the origin.
fn entity_transform(v: &KV) -> Mat4 {
    let s = vec3_key(v.at("scales"), Vec3::ONE);
    let o = vec3_key(v.at("origin"), Vec3::ZERO);
    let a = vec3_key(v.at("angles"), Vec3::ZERO);
    let r = Mat4::from_rotation_z(a.y.to_radians()) * Mat4::from_rotation_y(a.x.to_radians()) * Mat4::from_rotation_x(a.z.to_radians());
    Mat4::from_translation(o) * r * Mat4::from_scale(s)
}

/// rendercolor (0..255) and renderamt as the model's tint.
fn render_tint(v: &KV) -> [f32; 4] {
    let c = vec3_key(v.at("rendercolor"), Vec3::splat(255.0));
    let a = match v.at("renderamt") {
        KV::Null => 255.0,
        KV::Str(s) => s.trim().parse().unwrap_or(255.0),
        x => x.f32(),
    };
    [c.x / 255.0, c.y / 255.0, c.z / 255.0, a / 255.0]
}

/// Exports the map's geometry to `<dir>/<name>.glb` (textures beside it). Returns the file and counts.
pub fn export(vpk: &Path, game: &Path, name: &str, dir: &Path) -> Result<(PathBuf, Stats), String> {
    let loader = Loader::new(vpk, game)?;
    let world_bytes = loader.read_compiled(&format!("maps/{name}/world.vwrld")).ok_or("the map has no world")?;
    let world = Resource::parse(world_bytes)?.kv("DATA")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let scale = world.at("m_worldLightingInfo").at("m_vLightmapUvScale");
    let mut ex = Ex {
        loader: &loader,
        w: Writer::default(),
        mats: Materials::new(&loader, dir),
        nodes: Vec::new(),
        meshes: Vec::new(),
        mesh_by: HashMap::new(),
        models: HashMap::new(),
        lightmap_scale: [scale.idx(0).f64().unwrap_or(1.0) as f32, scale.idx(1).f64().unwrap_or(1.0) as f32],
        skipped: Vec::new(),
    };
    for n in world.at("m_worldNodes").arr() {
        let prefix = norm(n.at("m_worldNodePrefix").str());
        let Some(b) = loader.read(&format!("{prefix}.vwnod_c")) else {
            continue;
        };
        let node = Resource::parse(b)?.kv("DATA")?;
        ex.world_node(&node)?;
    }
    for lump in world.at("m_entityLumps").arr() {
        ex.entities(lump.str())?;
    }
    let Ex { w, mats, nodes, meshes, skipped, .. } = ex;
    let (materials, textures, images) = mats.finish()?;
    let stats = Stats { nodes: nodes.len(), meshes: meshes.len(), materials: materials.len(), images: images.len(), skipped };
    let scene_nodes: Vec<usize> = (0..nodes.len()).collect();
    let mut j = json!({
        "asset": { "generator": "Huss native map export", "version": "2.0" },
        "scene": 0,
        "scenes": [{ "name": name, "nodes": scene_nodes }],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "samplers": [{ "magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497 }],
    });
    if !textures.is_empty() {
        j["textures"] = json!(textures);
        j["images"] = json!(images);
    }
    let file = dir.join(format!("{name}.glb"));
    std::fs::write(&file, w.finish(j)).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok((file, stats))
}
