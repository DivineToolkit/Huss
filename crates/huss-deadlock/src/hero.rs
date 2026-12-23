//! A Deadlock hero as Source 2 Viewer exports it (.glb: skinned mesh, skeleton, every animation clip), turned into
//! the shared huss_core model and clips. A port of 1.2.7's glbhero.js convertGlbHero plus the parts of
//! character.js / app.js that set up a Deadlock character's materials.
//!
//! 1.2.7 mirrored X here and reversed the winding, and its Character mirrored X and reversed the winding again
//! (it was built for League's left-handed data). The two cancel, so the net result written here is the glTF's own
//! right-handed space, scaled to DEADLOCK_SCALE units per metre, with the glTF's own winding.

use crate::glb;
use crate::m4::{self, M4};
use huss_core::anim::{Clip, Interp, Keys, Track};
use huss_core::hash;
use huss_core::model::{Alpha, Bone, Constraint, ConstraintKind, ConstraintTarget, Image, Model, Part};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// App units per metre for everything Deadlock (heroes and maps).
pub const DEADLOCK_SCALE: f64 = 75.0;

/// A bone constraint as deadlock.js cached it (constraints.json): bones are Source 2 name hashes (murmur2).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConstraintDef {
    #[serde(rename = "type")]
    pub kind: String,
    pub bone: u32,
    #[serde(default)]
    pub name: String,
    pub targets: Vec<TargetDef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TargetDef {
    pub bone: u32,
    #[serde(default)]
    pub name: String,
    pub weight: f64,
    pub q: Vec<f64>,
    pub v: Vec<f64>,
}

/// The converted hero.
pub struct Hero {
    pub model: Model,
    /// Sorted by name (numbers in names by value), like 1.2.7's animation list.
    pub clips: Vec<Clip>,
    /// Notes for the page (repaired normals, unreadable textures).
    pub warnings: Vec<String>,
}

#[derive(Clone, Default)]
struct Maps {
    normal: Option<String>,
    orm: Option<String>,
    double_sided: bool,
    cutoff: Option<f64>,
    vertex_color: bool,
}

fn uses_vertex_color(m: &Value) -> bool {
    m["extras"]["vmat"]["IntParams"]["F_VERTEX_COLOR"].as_f64() == Some(1.0)
}

fn local_of(n: &Value) -> M4 {
    if let Some(a) = n["matrix"].as_array() {
        let mut m = [0.; 16];
        for (k, v) in a.iter().take(16).enumerate() {
            m[k] = v.as_f64().unwrap_or(0.);
        }
        return m;
    }
    let arr = |k: &str, d: &[f64]| -> Vec<f64> { n[k].as_array().map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.)).collect()).unwrap_or_else(|| d.to_vec()) };
    let t = arr("translation", &[0., 0., 0.]);
    let r = arr("rotation", &[0., 0., 0., 1.]);
    let s = arr("scale", &[1., 1., 1.]);
    m4::compose([t[0], t[1], t[2]], [r[0], r[1], r[2], r[3]], [s[0], s[1], s[2]])
}

fn idx(v: &Value) -> Option<usize> {
    v.as_u64().map(|x| x as usize)
}

/// A key for sorting names like `localeCompare(b, undefined, { numeric: true })`: case-insensitive, digit runs
/// by value, punctuation before digits before letters.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    fn tokens(s: &str) -> Vec<(u8, u128, String)> {
        let mut out = Vec::new();
        let cs: Vec<char> = s.chars().collect();
        let mut i = 0;
        while i < cs.len() {
            if cs[i].is_ascii_digit() {
                let st = i;
                while i < cs.len() && cs[i].is_ascii_digit() {
                    i += 1;
                }
                let d: String = cs[st..i].iter().collect();
                out.push((1, d.parse::<u128>().unwrap_or(u128::MAX), String::new()));
            } else {
                let c = cs[i];
                let class = if c.is_alphabetic() { 2 } else { 0 };
                out.push((class, 0, c.to_lowercase().collect()));
                i += 1;
            }
        }
        out
    }
    let (ta, tb) = (tokens(a), tokens(b));
    for (x, y) in ta.iter().zip(tb.iter()) {
        let o = x.0.cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2));
        if o != Ordering::Equal {
            return o;
        }
    }
    ta.len().cmp(&tb.len()).then_with(|| a.cmp(b))
}

/// Reads a hero's PNG next to the .glb: None for missing files and the decoder's placeholders (1x1, clear black).
/// Any other 1x1 image is kept: skins use them as solid colours.
fn read_png(dir: &Path, uri: &str, linear: bool) -> Result<Option<Image>, String> {
    let file = dir.join(uri);
    if !file.exists() {
        return Ok(None);
    }
    let img = image::open(&file).map_err(|e| format!("{uri}: {e}"))?.to_rgba8();
    let (w, h) = img.dimensions();
    let rgba = img.into_raw();
    if w == 1 && h == 1 && rgba == [0, 0, 0, 0] {
        return Ok(None);
    }
    // library.js readImage: every 97th pixel, any alpha below 250
    let mut has_alpha = false;
    let mut i = 3;
    while i < rgba.len() {
        if rgba[i] < 250 {
            has_alpha = true;
            break;
        }
        i += 4 * 97;
    }
    Ok(Some(Image { width: w, height: h, has_alpha, linear, rgba }))
}

/// Converts a decoded hero. `dir` holds the .glb's PNG textures; `mesh_visible` is one flag per glTF mesh
/// (deadlock.js defaultMeshes), `constraints` the model's bone constraints (deadlock.js boneConstraints).
pub fn convert(buf: &[u8], dir: &Path, hero: &str, label: &str, mesh_visible: Option<&[bool]>, constraints: Option<&[ConstraintDef]>) -> Result<Hero, String> {
    convert_with_sources(buf, dir, hero, label, mesh_visible, constraints).map(|(h, _)| h)
}

/// [`convert`], plus the PNG (file name, linear) each of the model's images was read from, in image order.
fn convert_with_sources(
    buf: &[u8],
    dir: &Path,
    hero: &str,
    label: &str,
    mesh_visible: Option<&[bool]>,
    constraints: Option<&[ConstraintDef]>,
) -> Result<(Hero, Vec<(String, bool)>), String> {
    let g = glb::parse(buf)?;
    let json = &g.json;
    let empty = vec![];
    let nodes = json["nodes"].as_array().unwrap_or(&empty);
    let meshes = json["meshes"].as_array().unwrap_or(&empty);
    let materials = json["materials"].as_array().unwrap_or(&empty);
    let mut parent_of = vec![-1i64; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        for c in n["children"].as_array().unwrap_or(&empty) {
            if let Some(c) = idx(c).filter(|&c| c < nodes.len()) {
                parent_of[c] = i as i64;
            }
        }
    }
    let world_of = |i: usize| -> M4 {
        let mut m = m4::IDENTITY;
        let mut k = i as i64;
        while k >= 0 {
            m = m4::mul(&local_of(&nodes[k as usize]), &m);
            k = parent_of[k as usize];
        }
        m
    };
    let mesh_name = |n: &Value| -> String { idx(&n["mesh"]).and_then(|m| meshes.get(m)).and_then(|m| m["name"].as_str()).unwrap_or("").to_string() };
    let short = |n: &Value| -> String { mesh_name(n).rsplit('.').next().unwrap_or("").to_string() };
    let prim_count = |n: &Value| idx(&n["mesh"]).and_then(|m| meshes.get(m)).and_then(|m| m["primitives"].as_array()).map_or(0, |p| p.len());
    let only = Regex::new(r"(?i)_only$").unwrap();
    let ui = Regex::new(r"(?i)(^|_)ui_").unwrap();

    // the body: every skinned mesh on the hero's skeleton; the separate "…_only" weapon variants are left out
    let skinned: Vec<usize> = (0..nodes.len()).filter(|&i| !nodes[i]["mesh"].is_null() && !nodes[i]["skin"].is_null()).collect();
    let mut cands: Vec<usize> = skinned.iter().copied().filter(|&i| !only.is_match(&mesh_name(&nodes[i]))).collect();
    cands.sort_by(|&a, &b| prim_count(&nodes[b]).cmp(&prim_count(&nodes[a])));
    let main = *cands.first().or(skinned.first()).ok_or("The decoded hero has no skinned mesh.")?;
    let main_skin = &nodes[main]["skin"];
    // alternates are left out too: menu faces ("head_ui_gritty") and variants named after another mesh
    let on_skin: Vec<usize> = skinned.iter().copied().filter(|&i| &nodes[i]["skin"] == main_skin && !only.is_match(&short(&nodes[i]))).collect();
    let names: Vec<String> = on_skin.iter().map(|&i| short(&nodes[i])).collect();
    let parts: Vec<usize> = on_skin
        .iter()
        .copied()
        .filter(|&i| {
            let s = short(&nodes[i]);
            !ui.is_match(&s) && !names.iter().any(|o| *o != s && s.starts_with(&format!("{o}_")))
        })
        .collect();
    let skin = &json["skins"][idx(main_skin).ok_or("bad skin")?];
    let joint_nodes: Vec<usize> = skin["joints"].as_array().unwrap_or(&empty).iter().filter_map(idx).collect();
    let mut joint_of: HashMap<usize, usize> = HashMap::new();
    for (j, &n) in joint_nodes.iter().enumerate() {
        joint_of.insert(n, j);
    }

    // skeleton: local transforms; the first joints also take any non-joint parents above them (scene orientation)
    let k = DEADLOCK_SCALE;
    let mut bones = Vec::with_capacity(joint_nodes.len());
    for (j, &node) in joint_nodes.iter().enumerate() {
        let n = &nodes[node];
        let mut parent = -1i32;
        let mut m = local_of(n);
        let mut p = parent_of[node];
        while p >= 0 {
            if let Some(&pj) = joint_of.get(&(p as usize)) {
                parent = pj as i32;
                break;
            }
            m = m4::mul(&local_of(&nodes[p as usize]), &m);
            p = parent_of[p as usize];
        }
        let (t, r, s) = m4::decompose(&m);
        let name = n["name"].as_str().filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| format!("joint{j}"));
        bones.push(Bone {
            hash: hash::elf(&name),
            name,
            parent,
            t: [(t[0] * k) as f32, (t[1] * k) as f32, (t[2] * k) as f32],
            r: [r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32],
            s: [s[0] as f32, s[1] as f32, s[2] as f32],
        });
    }

    // mesh: every part of the body, one after another
    struct Prim<'a> {
        p: &'a Value,
        node: usize,
        world: M4,
        mesh: String,
        mesh_index: usize,
    }
    let mut prims = Vec::new();
    for &i in &parts {
        let n = &nodes[i];
        let mi = idx(&n["mesh"]).unwrap();
        let world = world_of(i);
        for p in meshes[mi]["primitives"].as_array().unwrap_or(&empty) {
            if p["attributes"]["POSITION"].is_null() || p["indices"].is_null() {
                continue;
            }
            prims.push(Prim { p, node: i, world, mesh: if i == main { String::new() } else { short(n) }, mesh_index: mi });
        }
    }
    let shown = mesh_visible.filter(|v| v.len() == meshes.len());
    let mat_of = |p: &Value| idx(&p["material"]).and_then(|m| materials.get(m));
    let uses_colors = |p: &Value| !p["attributes"]["COLOR_0"].is_null() && mat_of(p).is_some_and(uses_vertex_color);
    let any_colors = prims.iter().any(|x| uses_colors(x.p));
    // parts can share one vertex block (a mod exported as one big mesh): each block is copied once
    let attr = |p: &Value, n: &str| p["attributes"][n].as_u64().map(|v| v.to_string()).unwrap_or_default();
    let block_key = |x: &Prim| {
        format!(
            "{}|{}|{}|{}|{}|{}|{}",
            x.node,
            attr(x.p, "POSITION"),
            attr(x.p, "NORMAL"),
            attr(x.p, "TEXCOORD_0"),
            attr(x.p, "JOINTS_0"),
            attr(x.p, "WEIGHTS_0"),
            if uses_colors(x.p) { attr(x.p, "COLOR_0") } else { String::new() }
        )
    };
    let mut vertex_count = 0usize;
    let mut index_count = 0usize;
    {
        let mut seen = HashSet::new();
        for x in &prims {
            if seen.insert(block_key(x)) {
                vertex_count += g.shape(idx(&x.p["attributes"]["POSITION"]).unwrap()).0;
            }
            index_count += g.shape(idx(&x.p["indices"]).unwrap()).0;
        }
    }
    let mut positions = vec![[0f32; 3]; vertex_count];
    let mut normals = vec![[0f32; 3]; vertex_count];
    let mut uvs = vec![[0f32; 2]; vertex_count];
    let mut joints = vec![[0u16; 4]; vertex_count];
    let mut weights = vec![[0f32; 4]; vertex_count];
    let mut indices = vec![0u32; index_count];
    let mut colors = if any_colors { vec![[255u8; 4]; vertex_count] } else { Vec::new() };
    struct Sub {
        name: String,
        mat: String,
        start_vertex: u32,
        vertex_count: u32,
        start_index: u32,
        index_count: u32,
    }
    let mut subs: Vec<Sub> = Vec::new();
    let mut hidden_parts: Vec<String> = Vec::new();
    let mut block_start: HashMap<String, usize> = HashMap::new();
    let (mut vo, mut io) = (0usize, 0usize);
    let nbones = bones.len();
    for x in &prims {
        let p = x.p;
        let ix = g.ints(idx(&p["indices"]).unwrap())?;
        let (mut lo, mut hi) = (u32::MAX, -1i64);
        for &v in &ix {
            lo = lo.min(v);
            hi = hi.max(v as i64);
        }
        if hi < 0 {
            lo = 0;
            hi = 0;
        }
        let key = block_key(x);
        let base = if let Some(&b) = block_start.get(&key) {
            b
        } else {
            block_start.insert(key, vo);
            let nm = m4::normal_matrix(&x.world);
            let pos = g.floats(idx(&p["attributes"]["POSITION"]).unwrap())?;
            let count = pos.len() / 3;
            let get = |n: &str| idx(&p["attributes"][n]);
            let nor = get("NORMAL").map(|a| g.floats(a)).transpose()?;
            let uv = get("TEXCOORD_0").map(|a| g.floats(a)).transpose()?;
            let jn = get("JOINTS_0").map(|a| g.ints(a)).transpose()?;
            let wt = get("WEIGHTS_0").map(|a| g.floats(a)).transpose()?;
            for i in 0..count {
                let w = m4::apply_point(&x.world, [pos[i * 3] as f64, pos[i * 3 + 1] as f64, pos[i * 3 + 2] as f64]);
                // stored as float32 first (glbhero), then scaled in float32 storage
                positions[vo + i] = [((w[0] as f32) as f64 * k) as f32, ((w[1] as f32) as f64 * k) as f32, ((w[2] as f32) as f64 * k) as f32];
                if let Some(nor) = &nor {
                    let n = m4::apply_normal(&nm, [nor[i * 3] as f64, nor[i * 3 + 1] as f64, nor[i * 3 + 2] as f64]);
                    normals[vo + i] = [n[0] as f32, n[1] as f32, n[2] as f32];
                }
                if let Some(uv) = &uv {
                    uvs[vo + i] = [uv[i * 2], uv[i * 2 + 1]];
                }
                for c in 0..4 {
                    // character.js: joints past the skeleton fall back to the first bone
                    let jv = jn.as_ref().and_then(|j| j.get(i * 4 + c)).copied().unwrap_or(0) as usize;
                    joints[vo + i][c] = if jv < nbones { jv as u16 } else { 0 };
                    weights[vo + i][c] = match &wt {
                        Some(wt) => wt.get(i * 4 + c).copied().unwrap_or(0.),
                        None => {
                            if c == 0 {
                                1.
                            } else {
                                0.
                            }
                        }
                    };
                }
            }
            if any_colors && uses_colors(p) {
                let ca = idx(&p["attributes"]["COLOR_0"]).unwrap();
                let vc = g.floats(ca)?;
                let n = g.shape(ca).1;
                // Source 2 paints them in sRGB; the shader wants linear
                let lin = |c: f64| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
                for i in 0..count {
                    for c in 0..3 {
                        let v = (vc.get(i * n + c).copied().unwrap_or(1.) as f64).clamp(0., 1.);
                        colors[vo + i][c] = (lin(v) * 255.).round() as u8;
                    }
                }
            }
            let b = vo;
            vo += count;
            b
        };
        // add the part
        let mut t = 0;
        while t + 2 < ix.len() {
            indices[io + t] = ix[t] + base as u32;
            indices[io + t + 1] = ix[t + 1] + base as u32;
            indices[io + t + 2] = ix[t + 2] + base as u32;
            t += 3;
        }
        let mat = mat_of(p);
        let mat_name = mat.and_then(|m| m["name"].as_str()).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| format!("part{}", subs.len()));
        let first = if x.mesh.is_empty() { mat_name.clone() } else { format!("{}: {}", x.mesh, mat_name) };
        let mut name = first.clone();
        let mut k2 = 2;
        while subs.iter().any(|s| s.name == name) {
            name = format!("{first} {k2}");
            k2 += 1;
        }
        if let Some(sh) = shown {
            if !sh[x.mesh_index] {
                hidden_parts.push(name.clone());
            }
        }
        subs.push(Sub {
            name,
            mat: mat_name,
            start_vertex: (base as i64 + lo as i64) as u32,
            vertex_count: (hi - lo as i64 + 1) as u32,
            start_index: io as u32,
            index_count: ix.len() as u32,
        });
        io += ix.len();
    }

    // textures: each material's colour, normal and ORM images, PNGs next to the .glb, looked up by material name
    let image_uri = |t: &Value| -> Option<String> {
        let tex = idx(&t["index"])?;
        let src = idx(&json["textures"][tex]["source"])?;
        let uri = json["images"][src]["uri"].as_str()?;
        Some(percent_decode(uri))
    };
    let mut colour_of: Vec<(String, String)> = Vec::new(); // material name -> base colour uri (Map: last set wins)
    let mut maps_of: Vec<(String, Maps)> = Vec::new();
    fn put<T>(v: &mut Vec<(String, T)>, k: &str, val: T) {
        if let Some(e) = v.iter_mut().find(|(n, _)| n == k) {
            e.1 = val;
        } else {
            v.push((k.to_string(), val));
        }
    }
    for m in materials {
        let mname = m["name"].as_str().unwrap_or("undefined");
        if let Some(b) = image_uri(&m["pbrMetallicRoughness"]["baseColorTexture"]) {
            put(&mut colour_of, mname, b);
        }
        let mp = Maps {
            normal: image_uri(&m["normalTexture"]),
            orm: image_uri(&m["pbrMetallicRoughness"]["metallicRoughnessTexture"]).or_else(|| image_uri(&m["occlusionTexture"])),
            double_sided: m["doubleSided"].as_bool().unwrap_or(false),
            cutoff: if m["alphaMode"].as_str() == Some("MASK") { Some(m["alphaCutoff"].as_f64().unwrap_or(0.5)) } else { None },
            vertex_color: uses_vertex_color(m) && any_colors,
        };
        put(&mut maps_of, mname, mp);
    }
    // app.js: keyed again by the lower-case name, in the first maps' order
    let mut colour_lc: HashMap<String, String> = HashMap::new();
    for (n, u) in &colour_of {
        colour_lc.insert(n.to_lowercase(), u.clone());
    }
    let mut maps_lc: HashMap<String, Maps> = HashMap::new();
    for (n, mp) in &maps_of {
        maps_lc.insert(n.to_lowercase(), mp.clone());
    }

    let mut warnings = Vec::new();
    // every PNG the parts ask for, decoded side by side first (the same requests, in the same order, as below)
    let mut wanted: Vec<(String, bool)> = Vec::new();
    for s in &subs {
        let ml = s.mat.to_lowercase();
        let mp = maps_lc.get(&ml);
        for (uri, linear) in [(colour_lc.get(&ml), false), (mp.and_then(|m| m.normal.as_ref()), true), (mp.and_then(|m| m.orm.as_ref()), true)] {
            if let Some(uri) = uri {
                if !wanted.iter().any(|(u, l)| u == uri && *l == linear) {
                    wanted.push((uri.clone(), linear));
                }
            }
        }
    }
    let mut decoded: HashMap<(String, bool), Result<Option<Image>, String>> = read_pngs(dir, &wanted).into_iter().zip(wanted.iter().cloned()).map(|(r, k)| (k, r)).collect();
    let mut images: Vec<Image> = Vec::new();
    let mut sources: Vec<(String, bool)> = Vec::new();
    let mut image_cache: HashMap<(String, bool), Option<(u32, bool)>> = HashMap::new();
    let mut image = |uri: Option<&String>, linear: bool, warnings: &mut Vec<String>| -> Option<(u32, bool)> {
        let uri = uri?;
        if let Some(&c) = image_cache.get(&(uri.clone(), linear)) {
            return c;
        }
        let got = match decoded.remove(&(uri.clone(), linear)).unwrap_or_else(|| read_png(dir, uri, linear)) {
            Ok(Some(img)) => {
                let a = img.has_alpha;
                images.push(img);
                sources.push((uri.clone(), linear));
                Some((images.len() as u32 - 1, a))
            }
            Ok(None) => None,
            Err(e) => {
                warnings.push(format!("texture {e}"));
                None
            }
        };
        image_cache.insert((uri.clone(), linear), got);
        got
    };
    let hidden_lc: HashSet<String> = hidden_parts.iter().map(|h| h.to_lowercase()).collect();
    let mut out_parts = Vec::with_capacity(subs.len());
    for s in &subs {
        let ml = s.mat.to_lowercase();
        let texture = image(colour_lc.get(&ml), false, &mut warnings);
        let mp = maps_lc.get(&ml).cloned();
        let normal_tex = mp.as_ref().and_then(|m| image(m.normal.as_ref(), true, &mut warnings)).map(|t| t.0);
        let orm_tex = mp.as_ref().and_then(|m| image(m.orm.as_ref(), true, &mut warnings)).map(|t| t.0);
        let cutout = texture.is_some_and(|t| t.1);
        let texture = texture.map(|t| t.0);
        out_parts.push(Part {
            name: s.name.clone(),
            start_index: s.start_index,
            index_count: s.index_count,
            start_vertex: s.start_vertex,
            vertex_count: s.vertex_count,
            texture,
            visible: !hidden_lc.contains(&s.name.to_lowercase()),
            // Deadlock part names are material names a mod author picks: none is taken for an effect by its name
            is_effect: false,
            alpha: if cutout { Alpha::Cutout } else { Alpha::Opaque },
            cutoff: if cutout { mp.as_ref().and_then(|m| m.cutoff).unwrap_or(0.3) as f32 } else { 0.0 },
            double_sided: mp.as_ref().is_some_and(|m| m.double_sided),
            normal_tex,
            orm_tex,
            vertex_color: mp.as_ref().is_some_and(|m| m.vertex_color) && any_colors,
            front: 0.0,
            flat: false,
            role: Default::default(),
            game_material: None,
        });
    }

    // clips: one per glTF animation, its tracks matched to joints by name hash
    let anims = json["animations"].as_array().unwrap_or(&empty);
    let mut clips = Vec::new();
    for anim in anims {
        let mut by_joint: Vec<(usize, Track)> = Vec::new();
        let mut duration = 0f32;
        let samplers = anim["samplers"].as_array().unwrap_or(&empty);
        for ch in anim["channels"].as_array().unwrap_or(&empty) {
            let Some(&j) = idx(&ch["target"]["node"]).and_then(|n| joint_of.get(&n)) else { continue };
            let Some(smp) = idx(&ch["sampler"]).and_then(|s| samplers.get(s)) else { continue };
            let (Some(inp), Some(outp)) = (idx(&smp["input"]), idx(&smp["output"])) else { continue };
            let times = g.floats(inp)?;
            let values = g.floats(outp)?;
            duration = duration.max(times.last().copied().unwrap_or(0.));
            let pos = match by_joint.iter().position(|(bj, _)| *bj == j) {
                Some(p) => p,
                None => {
                    by_joint.push((j, Track { bone_hash: bones[j].hash, ..Default::default() }));
                    by_joint.len() - 1
                }
            };
            let tr = &mut by_joint[pos].1;
            match ch["target"]["path"].as_str() {
                Some("rotation") => {
                    tr.r = Keys { times: times.clone(), values: values.chunks_exact(4).map(|q| [q[0], q[1], q[2], q[3]]).collect() };
                }
                Some("translation") => {
                    let sc = |v: f32| (v as f64 * k) as f32;
                    tr.t = Keys { times: times.clone(), values: values.chunks_exact(3).map(|v| [sc(v[0]), sc(v[1]), sc(v[2])]).collect() };
                }
                Some("scale") => {
                    tr.s = Keys { times: times.clone(), values: values.chunks_exact(3).map(|v| [v[0], v[1], v[2]]).collect() };
                }
                _ => {}
            }
        }
        let name = anim["name"].as_str().unwrap_or("clip");
        let name = name.rsplit('/').next().unwrap_or(name).to_string();
        if duration > 0. || !by_joint.is_empty() {
            clips.push(Clip {
                path: format!("deadlock:{hero}:{name}"),
                name,
                duration,
                fps: 30.,
                interp: Interp::Linear,
                tracks: by_joint.into_iter().map(|(_, t)| t).collect(),
                morphs: Vec::new(),
            });
        }
    }
    clips.sort_by(|a, b| natural_cmp(&a.name, &b.name));

    // constraints, as joint indices: only those whose bones are all here and whose bone no clip animates by itself
    let mut driven: Vec<(usize, Constraint)> = Vec::new();
    if let Some(cs) = constraints.filter(|c| !c.is_empty()) {
        let mut by_hash = HashMap::new();
        let mut by_name = HashMap::new();
        for (i, b) in bones.iter().enumerate() {
            by_hash.insert(hash::murmur2(&b.name), i);
            by_name.insert(b.name.to_lowercase(), i);
        }
        let find = |name: &str, bone: u32| by_name.get(&name.to_lowercase()).or_else(|| by_hash.get(&bone)).copied();
        let mut animated = HashSet::new();
        for anim in anims {
            let samplers = anim["samplers"].as_array().unwrap_or(&empty);
            for ch in anim["channels"].as_array().unwrap_or(&empty) {
                let Some(&j) = idx(&ch["target"]["node"]).and_then(|n| joint_of.get(&n)) else { continue };
                if ch["target"]["path"].as_str() != Some("rotation") || animated.contains(&j) {
                    continue;
                }
                let Some(o) = idx(&ch["sampler"]).and_then(|s| samplers.get(s)).and_then(|s| idx(&s["output"])) else { continue };
                if g.shape(o).0 < 2 {
                    continue;
                }
                let v = g.floats(o)?;
                if (4..v.len()).any(|i| (v[i] - v[i % 4]).abs() > 2e-3) {
                    animated.insert(j);
                }
            }
        }
        let depth = |i: usize| {
            let mut n = 0;
            let mut p = bones[i].parent;
            while p >= 0 && n < 999 {
                n += 1;
                p = bones[p as usize].parent;
            }
            n
        };
        for c in cs {
            let Some(bone) = find(&c.name, c.bone) else { continue };
            if animated.contains(&bone) {
                continue;
            }
            let targets: Vec<Option<ConstraintTarget>> = c
                .targets
                .iter()
                .map(|t| {
                    find(&t.name, t.bone).map(|b| ConstraintTarget {
                        bone: b as u16,
                        weight: t.weight as f32,
                        q: [0, 1, 2, 3].map(|i| t.q.get(i).copied().unwrap_or(if i == 3 { 1. } else { 0. }) as f32),
                        v: [0, 1, 2].map(|i| (t.v.get(i).copied().unwrap_or(0.) * 0.0254 * k) as f32),
                    })
                })
                .collect();
            if targets.iter().any(|t| t.as_ref().is_none_or(|t| t.bone as usize == bone)) {
                continue;
            }
            let targets: Vec<ConstraintTarget> = targets.into_iter().flatten().collect();
            let total: f64 = c.targets.iter().map(|t| t.weight).sum();
            let orient = c.kind == "orient";
            if if orient { targets.len() != 1 } else { total.abs() < 1e-3 } {
                continue;
            }
            driven.push((depth(bone), Constraint { kind: if orient { ConstraintKind::Orient } else { ConstraintKind::Point }, bone: bone as u16, targets }));
        }
        driven.sort_by_key(|d| d.0); // parents first (stable)
    }

    let mut model = Model {
        name: label.to_string(),
        positions,
        normals,
        uvs,
        colors,
        joints,
        weights,
        indices,
        parts: out_parts,
        bones,
        images,
        constraints: driven.into_iter().map(|d| d.1).collect(),
        lit: true,
        toon: false,
        morphs: Vec::new(),
        game: "deadlock".into(),
    };
    for note in model.repair_normals() {
        warnings.push(format!("normals {note}"));
    }
    Ok((Hero { model, clips, warnings }, sources))
}

/// Reads PNGs next to the .glb side by side (results in the order asked).
fn read_pngs(dir: &Path, wanted: &[(String, bool)]) -> Vec<Result<Option<Image>, String>> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut out: Vec<Option<Result<Option<Image>, String>>> = (0..wanted.len()).map(|_| None).collect();
    let slots: Vec<std::sync::Mutex<&mut Option<Result<Option<Image>, String>>>> = out.iter_mut().map(std::sync::Mutex::new).collect();
    std::thread::scope(|sc| {
        for _ in 0..threads.min(wanted.len()) {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((uri, linear)) = wanted.get(i) else { break };
                    **slots[i].lock().unwrap() = Some(read_png(dir, uri, *linear));
                }
            });
        }
    });
    drop(slots);
    out.into_iter().map(|r| r.unwrap_or(Ok(None))).collect()
}

/// decodeURIComponent for image URIs (a bad escape is left as it is).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Loads a cached hero: the .glb file plus its folder's textures.
///
/// The conversion (reading the .glb's tens of MB of JSON, every clip) is kept beside the .glb as `<hero>.hcache`:
/// the model without its pixels, the clips and the notes, zstd-packed. The next open reads that and only decodes the
/// PNGs. It is used only while the .glb, the PNGs and the conversion inputs are exactly what it was made from.
pub fn load(glb: &Path, hero: &str, label: &str, mesh_visible: Option<&[bool]>, constraints: Option<&[ConstraintDef]>) -> Result<Hero, String> {
    let dir = glb.parent().unwrap_or(Path::new("."));
    let cache = glb.with_extension("hcache");
    let key = cache_key(glb, hero, label, mesh_visible, constraints);
    if let Some(key) = &key {
        if let Some(h) = cache::read(&cache, key, dir) {
            return Ok(h);
        }
    }
    let buf = std::fs::read(glb).map_err(|e| format!("Could not read the decoded {label} ({e})"))?;
    let (h, sources) = convert_with_sources(&buf, dir, hero, label, mesh_visible, constraints)?;
    if let Some(key) = key {
        // written off the opening path: the hero is shown while this is saved
        let model = Model { images: Vec::new(), ..h.model.clone() };
        let (clips, warnings, dir) = (h.clips.clone(), h.warnings.clone(), dir.to_path_buf());
        std::thread::spawn(move || cache::write(&cache, &key, &dir, &model, &clips, &warnings, &sources));
    }
    Ok(h)
}

/// Makes sure `load` will find the hero's conversion kept (converting it now if not), without holding the result:
/// for the other heroes of an opened skin, ahead of time.
pub fn ensure_cached(glb: &Path, hero: &str, label: &str, mesh_visible: Option<&[bool]>, constraints: Option<&[ConstraintDef]>) {
    let Some(key) = cache_key(glb, hero, label, mesh_visible, constraints) else { return };
    let path = glb.with_extension("hcache");
    if cache::has(&path, &key) {
        return;
    }
    let dir = glb.parent().unwrap_or(Path::new("."));
    let Ok(buf) = std::fs::read(glb) else { return };
    if let Ok((h, sources)) = convert_with_sources(&buf, dir, hero, label, mesh_visible, constraints) {
        let model = Model { images: Vec::new(), ..h.model };
        cache::write(&path, &key, dir, &model, &h.clips, &h.warnings, &sources);
    }
}

/// What a converted hero depends on besides its PNGs (checked one by one): the .glb's size and time, the names and
/// the cached mesh flags and constraints, this format and the app's version (a new build converts once again).
fn cache_key(glb: &Path, hero: &str, label: &str, mesh_visible: Option<&[bool]>, constraints: Option<&[ConstraintDef]>) -> Option<String> {
    use sha1::{Digest, Sha1};
    let meta = std::fs::metadata(glb).ok()?;
    let text = format!(
        "{}|{}|{}|{}|{hero}|{label}|{}|{}",
        cache::VERSION,
        env!("CARGO_PKG_VERSION"),
        meta.len(),
        crate::skin::mtime_ms(&meta),
        serde_json::to_string(&mesh_visible).ok()?,
        serde_json::to_string(&constraints).ok()?
    );
    Some(Sha1::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect())
}

mod cache {
    use super::*;
    use std::io::Write;

    /// Bumped whenever the conversion's output changes (the model and clip packs carry their own versions too).
    pub const VERSION: u32 = 1;
    const MAGIC: &[u8; 4] = b"HUSH";

    fn put(out: &mut Vec<u8>, b: &[u8]) {
        out.extend_from_slice(&(b.len() as u32).to_le_bytes());
        out.extend_from_slice(b);
    }

    fn take<'a>(b: &'a [u8], p: &mut usize) -> Option<&'a [u8]> {
        let n = u32::from_le_bytes(b.get(*p..*p + 4)?.try_into().ok()?) as usize;
        let s = b.get(*p + 4..*p + 4 + n)?;
        *p += 4 + n;
        Some(s)
    }

    /// A PNG's size and time, so a changed file is noticed.
    fn stamp(dir: &Path, uri: &str) -> String {
        std::fs::metadata(dir.join(uri)).map(|m| format!("{}|{}", m.len(), crate::skin::mtime_ms(&m))).unwrap_or_default()
    }

    pub fn write(path: &Path, key: &str, dir: &Path, model: &Model, clips: &[Clip], warnings: &[String], sources: &[(String, bool)]) {
        let mut body = Vec::new();
        put(&mut body, &huss_core::pack::pack(model));
        put(&mut body, &huss_core::pack::pack_clips(clips));
        put(&mut body, serde_json::to_string(warnings).unwrap_or_default().as_bytes());
        let src: Vec<(&str, bool, String)> = sources.iter().map(|(u, l)| (u.as_str(), *l, stamp(dir, u))).collect();
        put(&mut body, serde_json::to_string(&src).unwrap_or_default().as_bytes());
        let Ok(packed) = zstd::bulk::compress(&body, 3) else { return };
        let mut out = Vec::with_capacity(packed.len() + 64);
        out.extend_from_slice(MAGIC);
        put(&mut out, key.as_bytes());
        out.extend_from_slice(&(body.len() as u64).to_le_bytes());
        out.extend_from_slice(&packed);
        // a name of its own: two writers (the background and an open) never share one file
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let tmp = path.with_extension(format!("hcache.{}-{}.part", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let ok = std::fs::File::create(&tmp).and_then(|mut f| f.write_all(&out)).is_ok();
        if !ok || std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// Whether the file holds a conversion for `key` (its PNGs are checked when it is read).
    pub fn has(path: &Path, key: &str) -> bool {
        use std::io::Read;
        let mut head = vec![0u8; 8 + key.len()];
        std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok()
            && &head[0..4] == MAGIC
            && u32::from_le_bytes(head[4..8].try_into().unwrap()) as usize == key.len()
            && &head[8..] == key.as_bytes()
    }

    pub fn read(path: &Path, key: &str, dir: &Path) -> Option<Hero> {
        let b = std::fs::read(path).ok()?;
        if b.get(0..4)? != MAGIC {
            return None;
        }
        let mut p = 4;
        if take(&b, &mut p)? != key.as_bytes() {
            return None;
        }
        let len = u64::from_le_bytes(b.get(p..p + 8)?.try_into().ok()?) as usize;
        let body = zstd::bulk::decompress(b.get(p + 8..)?, len).ok()?;
        let mut q = 0;
        let mut model = huss_core::pack::unpack(take(&body, &mut q)?).ok()?;
        let clips = huss_core::pack::unpack_clips(take(&body, &mut q)?).ok()?;
        let warnings: Vec<String> = serde_json::from_slice(take(&body, &mut q)?).ok()?;
        let src: Vec<(String, bool, String)> = serde_json::from_slice(take(&body, &mut q)?).ok()?;
        if src.iter().any(|(u, _, st)| stamp(dir, u) != *st) {
            return None;
        }
        let wanted: Vec<(String, bool)> = src.into_iter().map(|(u, l, _)| (u, l)).collect();
        let mut images = Vec::with_capacity(wanted.len());
        for r in read_pngs(dir, &wanted) {
            // every image the conversion kept read back as it did then
            images.push(r.ok()??);
        }
        model.images = images;
        Some(Hero { model, clips, warnings })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["idle_10", "idle_2", "Idle_1", "attack", "a_b", "ab"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["a_b", "ab", "attack", "Idle_1", "idle_2", "idle_10"]);
    }

    #[test]
    fn uri_decode() {
        assert_eq!(percent_decode("a%20b.png"), "a b.png");
        assert_eq!(percent_decode("100%"), "100%");
    }
}
