//! What XXMI drew, read back by the helper (`capture.json`, the buffers and the mod's textures), made into a model.
//!
//! Each draw is taken as the game's shader would see it: vertex buffer 0 the skinned positions and normals (the
//! skinning pass runs in the bind pose, so Huss poses the model itself), 1 the texture coordinates in the game's
//! layout for that renderer, 2 the skinning; pixel shader slots 3..6 the colour, normal, light and material map.
//! Draws with colour writes off (shadow helpers) are left out, and so is the game's own face (the game rig gives it,
//! with its face shading); a face texture the mod swaps is kept as the face's.

use super::table::{Comp, Draw as TableDraw, Table};
use crate::mesh::{Blend, Builder, Loaded, Maps};
use huss_core::model::Image;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct CapDraw {
    host_draw: i32,
    indexed: bool,
    count: u32,
    start: u32,
    base: i32,
    vb: Vec<Option<(usize, u32, u32)>>,
    ib: Option<(usize, u32, u32)>,
    ps: Vec<(u32, usize)>,
    color: bool,
    /// The blend stream of the skinning draw that wrote vb0, when it is not vb2 (see the helper's `CapDraw`).
    #[serde(default)]
    skin_blend: Option<(usize, u32, u32)>,
}

/// Whether a draw's blend stream belongs to another mesh: a mod that skins its mesh in a compute pass of its own
/// (EvelynSplice's body and hair) draws it with the game's blend buffer still bound at vb2, so the whole position and
/// texcoord buffers hold one count of vertices and the blend buffer another. Its weights are not these vertices', so
/// the mesh goes without (each vertex then moves as the game's mesh nearest it does). Streams as (bytes, stride,
/// offset); buffers read from an offset (shared by several meshes) never count as foreign.
fn foreign_blend(pos: (usize, u32, u32), tex: Option<(usize, u32, u32)>, blend: Option<(usize, u32, u32)>) -> bool {
    let whole = |len: usize, s: u32| len / s.max(1) as usize;
    match (tex, blend) {
        (Some((t, ts, 0)), Some((l, ls, 0))) if pos.2 == 0 => whole(t, ts) == whole(pos.0, pos.1) && whole(l, ls) != whole(pos.0, pos.1),
        _ => false,
    }
}

/// The blend stream a colour draw's vertices were skinned with: the skinning pass's when it bound one other than vb2
/// (an older export binds its blend buffer there only; the colour draw keeps the game's at vb2, which belongs to
/// another mesh: too short and the mod's vertices past its end get no weights, too long and they get another mesh's).
fn blend_stream(d: &CapDraw) -> Option<(usize, u32, u32)> {
    d.skin_blend.or(d.vb.get(2).copied().flatten())
}

#[derive(Deserialize)]
struct CapBuffer {
    file: String,
    #[serde(default)]
    scene: bool,
}

#[derive(Deserialize)]
struct CapTexture {
    table: Option<usize>,
    file: Option<String>,
}

#[derive(Deserialize)]
struct CaptureFile {
    draws: Vec<CapDraw>,
    buffers: Vec<CapBuffer>,
    textures: Vec<CapTexture>,
    #[serde(default)]
    tex_dir: Option<PathBuf>,
    #[serde(default)]
    errors: Vec<String>,
}

/// What the model is built from besides the capture.
pub struct Inputs<'a> {
    pub table: &'a Table,
    pub table_dir: &'a Path,
    /// Scene draw index (the helper's `host_draw`) -> table draw index.
    pub scene_draws: &'a [usize],
    /// Scene texture index -> table texture name.
    pub scene_textures: &'a [String],
    /// The mod's object names by (index count, first index) of its `drawindexed` lines.
    pub names: &'a HashMap<(u32, u32), String>,
    /// The game draws the mod redraws its own way: (index buffer hash, first index or None for any).
    pub redrawn: &'a std::collections::HashSet<(String, Option<u32>)>,
    pub agent: &'a str,
    /// Take the game's draws alone as the model (a mod that only adds an effect to them).
    pub game_only: bool,
}

fn f16(h: u16) -> f32 {
    super::table::half_to_f32(h)
}

fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// Where TEXCOORD0 and COLOR sit in a texcoord buffer of `stride` bytes for this renderer: (uv offset, half floats),
/// colour offset. The game's layout when the stride matches it (or matches it with halves widened to floats, as the
/// game's meshes with blendshapes have them).
fn uv_layout(comp: Option<&Comp>, stride: u32) -> ((u32, bool), Option<u32>) {
    if let Some(c) = comp {
        let find = |widen: bool| {
            let mut off = 0u32;
            let mut uv = None;
            let mut col = None;
            for (name, _, fmt, dim) in &c.layout {
                let size = match fmt.as_str() {
                    "unorm8" | "snorm8" => *dim,
                    "f16" if !widen => 2 * dim,
                    _ => 4 * dim,
                };
                if name == "TEXCOORD0" || (uv.is_none() && name.starts_with("TEXCOORD") && !c.layout.iter().any(|l| l.0 == "TEXCOORD0")) {
                    uv = Some((off, fmt == "f16" && !widen));
                }
                if name == "COLOR" && fmt == "unorm8" {
                    col = Some(off);
                }
                off += size;
            }
            (off.div_ceil(4) * 4 == stride || off == stride).then_some((uv, col))
        };
        // the table's own offsets when the stride is the table's
        if c.tex_stride == stride {
            let uv = c.layout.iter().find(|l| l.0 == "TEXCOORD0").or_else(|| c.layout.iter().find(|l| l.0.starts_with("TEXCOORD"))).map(|l| (l.1, l.2 == "f16"));
            let col = c.layout.iter().find(|l| l.0 == "COLOR" && l.2 == "unorm8").map(|l| l.1);
            if let Some(uv) = uv {
                return (uv, col);
            }
        }
        for widen in [false, true] {
            if let Some((Some(uv), col)) = find(widen) {
                return (uv, col);
            }
        }
    }
    // a ZZMI texcoord buffer: colour bytes, then halves
    if stride >= 8 { ((4, true), Some(0)) } else { ((0, true), None) }
}

/// Whether the mod meant to draw something of its own where XXMI dropped this submesh (`first`) of `comp`: a section
/// of it (`redrawn`, see `replay::redrawn`) skips there and draws, swaps a buffer or runs a list. A whole-mesh section
/// can name any of the mesh's buffers (XXMI Tools puts the skip and the redraw on the blend buffer's hash); one for a
/// single submesh names the index buffer and its first index.
fn redraws(comp: &Comp, first: u32, redrawn: &std::collections::HashSet<(String, Option<u32>)>) -> bool {
    comp.hash.all().any(|h| redrawn.contains(&(h.to_string(), None))) || redrawn.contains(&(comp.hash.ib.clone(), Some(first)))
}

/// Builds the model of the draws in `dir/capture.json`.
pub fn build(dir: &Path, inp: &Inputs, name: &str, step: Option<Box<dyn Fn(&str) + Send>>) -> Result<Loaded, String> {
    let cap: CaptureFile = serde_json::from_slice(&std::fs::read(dir.join("capture.json")).map_err(|e| format!("capture: {e}"))?).map_err(|e| format!("capture: {e}"))?;
    let tex_dir = cap.tex_dir.clone().unwrap_or_else(|| dir.join("tex"));
    let mut b = Builder::new(name);
    b.step = step;
    b.agent = Some(inp.agent.to_string());
    for e in &cap.errors {
        b.warnings.push(format!("replay: {e}"));
    }
    let mut bufs: HashMap<usize, Vec<u8>> = HashMap::new();
    let mut buf = |i: usize| -> Option<Vec<u8>> {
        if let Some(v) = bufs.get(&i) {
            return Some(v.clone());
        }
        let v = std::fs::read(dir.join(&cap.buffers.get(i)?.file)).ok()?;
        bufs.insert(i, v.clone());
        Some(v)
    };
    // (capture texture, as a data map) -> image
    let mut images: HashMap<(usize, bool), Option<u32>> = HashMap::new();
    let mut image = |b: &mut Builder, t: usize, map: bool, alpha: bool, normal: bool| -> Option<u32> {
        if let Some(&i) = images.get(&(t, map)) {
            return i;
        }
        let ct = cap.textures.get(t)?;
        let read: Result<Image, String> = match (ct.table, &ct.file) {
            (Some(ti), _) => {
                let n = inp.scene_textures.get(ti).map_or("?", |n| n.as_str());
                match inp.table.textures.get(n).and_then(|x| x.png.as_ref()) {
                    // the game's pictures run bottom-up against the mods'
                    Some(p) => crate::material::read_png(&inp.table_dir.join(p), true),
                    None => Err(format!("{n}: no picture of it was read from the game")),
                }
            }
            (None, Some(f)) => crate::texcache::dds_file(&tex_dir.join(f)).map(|i| (*i).clone()),
            _ => Err("texture not read back".into()),
        };
        let got = match read {
            Ok(mut img) => {
                if map {
                    img.linear = true;
                    // a two-channel normal map (BC5) has no blue: the game's blue is a shading bias, none here
                    if normal && img.rgba.chunks_exact(4).all(|p| p[2] == 0) {
                        for p in img.rgba.chunks_exact_mut(4) {
                            p[2] = 128;
                        }
                    }
                } else {
                    img = crate::texcache::colour(&img, alpha);
                }
                Some(b.push_image(img))
            }
            Err(e) => {
                b.warnings.push(format!("replay texture: {e}"));
                None
            }
        };
        images.insert((t, map), got);
        got
    };
    // a draw of the game's own mesh (the scene's buffers), not of one the mod made
    let scene_buf = |i: usize| cap.buffers.get(i).is_some_and(|b| b.scene);
    let game = |d: &CapDraw| d.ib.is_none_or(|ib| scene_buf(ib.0)) && d.vb.get(1).copied().flatten().is_none_or(|v| scene_buf(v.0));
    let mod_tex = |d: &CapDraw| d.ps.iter().any(|p| cap.textures.get(p.1).is_some_and(|t| t.table.is_none()));
    let comps: HashMap<&str, &Comp> = inp.table.comps.iter().map(|c| (c.name.as_str(), c)).collect();
    // the scene's colour draws XXMI left out (skipped by a section of the mod: only XXMI can drop one), and whether
    // the mod meant to draw something its own way there
    let skipped: Vec<&TableDraw> = (0..inp.scene_draws.len())
        .filter(|h| !cap.draws.iter().any(|d| d.host_draw == *h as i32))
        .filter_map(|h| inp.table.draws.get(inp.scene_draws[h]))
        .filter(|td| td.family.is_some())
        .collect();
    let meant = |td: &TableDraw| comps.get(td.comp.as_str()).is_some_and(|c| redraws(c, td.first, inp.redrawn));
    // a mod that only hides parts of the game's mesh (a submesh skipped, nothing drawn there) shows the game's draws
    // XXMI let through; one that skipped a part to draw it its own way and drew nothing did not run here as in game
    let hides = !skipped.is_empty() && !skipped.iter().any(|td| meant(td));
    if !inp.game_only && !hides && cap.buffers.iter().any(|b| b.scene) && !cap.draws.iter().any(|d| d.color && (!game(d) || mod_tex(d))) {
        return Err("XXMI drew nothing of the mod (none of its overrides matched the game's draws)".into());
    }
    // the renderers the rig has a mesh of: any copy of one (another block's, a patch's with a few vertices more or
    // fewer: the hair the game draws now beside the rig's older copy) is skinned by the rig, its bones found by where
    // its vertices lie (`gamerig::apply`)
    let rig_renderers: std::collections::HashSet<&str> = inp.table.comps.iter().filter(|c| c.copies.iter().any(|i| i.rig)).map(|c| c.group.as_str()).collect();
    // vertex buffers read once per set: (vb0, offset, vb1, vb2) -> (first vertex, count)
    let mut sets: HashMap<(usize, u32, Option<usize>, Option<usize>), Option<(u32, u32)>> = HashMap::new();
    let mut used_names: HashMap<String, u32> = HashMap::new();
    let mut face_from_mod = false;
    // the face renderers whose main draw (the first submesh, which binds the colour map) XXMI let through as the game's
    let mut faces_game: std::collections::HashSet<String> = std::collections::HashSet::new();
    // the renderers the rig has no mesh of that drew something kept here, with the comp they drew it as
    let mut table_only: HashMap<String, String> = HashMap::new();
    let has_bones = |c: &Comp| Table::bin(inp.table_dir, &c.name, "bones").metadata().is_ok_and(|m| m.len() >= 52);
    let total = cap.draws.len();
    for (n, d) in cap.draws.iter().enumerate() {
        if n % 8 == 0 {
            b.say(&format!("Building the model ({n} of {total} draws)"));
        }
        if !d.color || d.count < 3 {
            continue;
        }
        let Some(td): Option<&TableDraw> = usize::try_from(d.host_draw).ok().and_then(|h| inp.scene_draws.get(h)).and_then(|&i| inp.table.draws.get(i)) else { continue };
        let comp = comps.get(td.comp.as_str()).copied();
        let face = td.family.as_deref() == Some("face");
        let Some(Some((vb0, stride0, off0))) = d.vb.first().copied() else { continue };
        if stride0 < 24 {
            continue;
        }
        let vb1 = d.vb.get(1).copied().flatten();
        // the weights: those the skinning pass read for these vertices
        let vb2 = blend_stream(d);
        // the game's own face: the rig gives it, with the colour map this draw binds: the mod's when it swaps it, else
        // the game's from the draw table
        if face && game(d) {
            if td.sub == 0 {
                faces_game.insert(comp.map_or_else(|| td.comp.clone(), |c| c.group.clone()));
            }
            // the face's own colour map is its first submesh's (others: eyes, brows, shadow)
            if let Some(&(_, t)) = d.ps.iter().find(|p| p.0 == 3)
                && td.sub == 0
            {
                let from_mod = cap.textures.get(t).is_some_and(|x| x.table.is_none());
                if (from_mod && !face_from_mod) || b.face_tex.is_none() {
                    if let Some(img) = image(&mut b, t, false, true, false) {
                        b.face_tex = Some(img);
                        face_from_mod = from_mod;
                    }
                }
            }
            continue;
        }
        // the game's own mesh of a renderer the rig has no mesh of (the weapon of an agent whose weapon has its own
        // Animator): kept when the agent's screen shows it (not an optional renderer: another outfit's piece) and
        // the draw table holds its bone list, which poses it with its own bones as the game does
        // (`gamerig::add_table_renderers`), as for a mod's mesh drawn there. With no bone list the rig cannot skin it
        // (its bones hang off the hands, far from the body in the bind pose): left out, as the ini reader leaves it
        if game(d) && !mod_tex(d) && comp.is_some_and(|c| !c.copies.is_empty() && !rig_renderers.contains(c.group.as_str()) && (c.optional || !has_bones(c))) {
            continue;
        }
        let key = (vb0, off0, vb1.map(|v| v.0), vb2.map(|v| v.0));
        let set = match sets.get(&key) {
            Some(s) => *s,
            None => {
                let s = (|| {
                    let p = buf(vb0)?;
                    let mut count = (p.len().saturating_sub(off0 as usize)) / stride0 as usize;
                    let tb = vb1.and_then(|(i, s, o)| Some((buf(i)?, s, o)));
                    let bb = vb2.and_then(|(i, s, o)| Some((buf(i)?, s, o)));
                    if let Some((t, s, o)) = &tb {
                        count = count.min(t.len().saturating_sub(*o as usize) / (*s).max(1) as usize);
                    }
                    if count == 0 {
                        return None;
                    }
                    let at = |i: usize| off0 as usize + i * stride0 as usize;
                    let pos: Vec<[f32; 3]> = (0..count).map(|i| [f32_at(&p, at(i)), f32_at(&p, at(i) + 4), f32_at(&p, at(i) + 8)]).collect();
                    let nrm: Vec<[f32; 3]> = (0..count).map(|i| [f32_at(&p, at(i) + 12), f32_at(&p, at(i) + 16), f32_at(&p, at(i) + 20)]).collect();
                    let (uv, col) = match &tb {
                        Some((t, s, o)) => {
                            let ((uo, half), co) = uv_layout(comp, *s);
                            let base = |i: usize| *o as usize + i * *s as usize;
                            let uv: Vec<[f32; 2]> = (0..count)
                                .map(|i| {
                                    let q = base(i) + uo as usize;
                                    if half {
                                        [f16(u16::from_le_bytes([t[q], t[q + 1]])), f16(u16::from_le_bytes([t[q + 2], t[q + 3]]))]
                                    } else if q + 8 <= t.len() {
                                        [f32_at(t, q), f32_at(t, q + 4)]
                                    } else {
                                        [0.0, 0.0]
                                    }
                                })
                                .collect();
                            let col: Option<Vec<[u8; 4]>> = co.map(|c| (0..count).map(|i| {
                                let q = base(i) + c as usize;
                                [t[q], t[q + 1], t[q + 2], t[q + 3]]
                            }).collect());
                            (uv, col)
                        }
                        None => (vec![[0.0, 0.0]; count], None),
                    };
                    let foreign = foreign_blend((p.len(), stride0, off0), tb.as_ref().map(|t| (t.0.len(), t.1, t.2)), bb.as_ref().map(|x| (x.0.len(), x.1, x.2)));
                    let blend: Option<Vec<Blend>> = bb.filter(|_| !foreign).and_then(|(bytes, s, o)| crate::mesh::read_blend(bytes.get(o as usize..)?, s as usize, count));
                    let first = b.vertices(&pos, &nrm, &uv, blend.as_deref());
                    if let Some(col) = col {
                        b.model.colors[first as usize..first as usize + count].copy_from_slice(&col);
                    }
                    Some((first, count as u32))
                })();
                sets.insert(key, s);
                s
            }
        };
        let Some((first, vcount)) = set else { continue };
        if let Some(c) = comp.filter(|c| !rig_renderers.contains(c.group.as_str())) {
            table_only.entry(c.group.clone()).or_insert_with(|| c.name.clone());
        }
        // which renderer drew these vertices (a set drawn by two is neither's)
        if let (Some(c), Some(&g)) = (comp, b.group.get(first as usize)) {
            let r = b.renderer.entry(g).or_insert_with(|| c.group.clone());
            if *r != c.group {
                r.clear();
            }
        }
        let idx: Vec<u32> = if d.indexed {
            let Some((ib, fmt, ioff)) = d.ib else { continue };
            let Some(ibytes) = buf(ib) else { continue };
            let wide = fmt == 42; // R32_UINT, else R16_UINT
            let w = if wide { 4 } else { 2 };
            let s = ioff as usize + d.start as usize * w;
            let mut e = s + d.count as usize * w;
            // a count past the end of the buffer (a mod's `drawindexed` left from an older export): the GPU reads
            // zeros there, triangles of nothing, so the draw is what the buffer holds
            if e > ibytes.len() {
                let whole = ibytes.len().saturating_sub(s) / (3 * w) * (3 * w);
                if whole == 0 {
                    b.warnings.push(format!("replay: a draw starts past its index buffer ({s} > {})", ibytes.len()));
                    continue;
                }
                e = s + whole;
            }
            ibytes[s..e]
                .chunks_exact(w)
                .map(|c| (if wide { u32::from_le_bytes(c.try_into().unwrap()) } else { u16::from_le_bytes(c.try_into().unwrap()) as u32 } as i64 + d.base as i64).max(0) as u32)
                .collect()
        } else {
            (d.start..d.start + d.count).collect()
        };
        let slot = |s: u32| d.ps.iter().find(|p| p.0 == s).map(|p| p.1);
        let texture = slot(3).and_then(|t| image(&mut b, t, false, false, false));
        let maps = Maps {
            normal: slot(4).and_then(|t| image(&mut b, t, true, true, true)),
            light: slot(5).and_then(|t| image(&mut b, t, true, true, false)),
            material: slot(6).and_then(|t| image(&mut b, t, true, true, false)),
        };
        // named as the modder named the object it draws, else after the game's renderer
        let base_name = inp.names.get(&(d.count, d.start)).cloned().unwrap_or_else(|| comp.map_or(td.comp.clone(), |c| c.group.clone()));
        let k = used_names.entry(base_name.clone()).or_insert(0);
        *k += 1;
        let pname = if *k == 1 { base_name } else { format!("{base_name} {k}") };
        if b.part(pname, &idx, first, vcount, texture, maps) {
            let pi = b.model.parts.len() - 1;
            b.part_first.insert(pi, td.first);
        }
    }
    if b.model.parts.is_empty() {
        return Err("XXMI drew nothing of the character".into());
    }
    // the rig's face meshes stand in for these draws only (`gamerig::keeps_face`)
    b.faces_kept = Some(faces_game);
    for (group, comp) in table_only {
        if let Ok(bytes) = std::fs::read(Table::bin(inp.table_dir, &comp, "bones")) {
            b.table_bones.insert(group, table_bones(&bytes));
        }
    }
    b.finish()
}

/// A comp's `bones` file: per bone its Unity path hash and bind pose (3x4 rows), 52 bytes each.
fn table_bones(bytes: &[u8]) -> Vec<(u32, [f32; 12])> {
    bytes
        .chunks_exact(52)
        .map(|c| {
            let f = |k: usize| f32::from_le_bytes(c[4 + k * 4..8 + k * 4].try_into().unwrap());
            (u32::from_le_bytes(c[0..4].try_into().unwrap()), std::array::from_fn(f))
        })
        .collect()
}

/// The object names a mod's inis give its draws: the `; Name` comment XXMI Tools writes above each `drawindexed`,
/// by (index count, first index). A draw with no such comment is named after its section, when the section holds that
/// one draw ("TextureOverrideCaesarHairA" -> "CaesarHairA"), as the ini reader names it.
pub fn object_names(inis: &[super::keys::ModIni]) -> HashMap<(u32, u32), String> {
    let mut out = HashMap::new();
    let mut by_section: Vec<((u32, u32), String)> = Vec::new();
    for m in inis {
        for s in m.ini.sections.iter().filter(|s| s.name.to_lowercase().starts_with("textureoverride")) {
            let mut last: Option<String> = None;
            let mut draws = Vec::new();
            for l in &s.lines {
                match l {
                    crate::ini::Line::Comment(c) => last = crate::ini::object_name(c),
                    crate::ini::Line::Set(k, v) if k.trim().eq_ignore_ascii_case("drawindexed") => {
                        let n: Vec<u32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                        if let [count, first, ..] = n.as_slice() {
                            draws.push((*count, *first));
                            if let Some(name) = last.take() {
                                out.entry((*count, *first)).or_insert(name);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if let [one] = draws.as_slice() {
                let name = &s.name[s.name.len().min("textureoverride".len())..];
                if !name.is_empty() {
                    by_section.push((*one, name.to_string()));
                }
            }
        }
    }
    for (k, name) in by_section {
        out.entry(k).or_insert(name);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texcoord_layouts() {
        let c = Comp {
            name: "A".into(),
            group: "A".into(),
            asset: "A".into(),
            vertices: 3,
            dynamic: false,
            tex_stride: 32,
            blend_stride: 32,
            layout: vec![("COLOR".into(), 0, "unorm8".into(), 4), ("TEXCOORD0".into(), 4, "f16".into(), 2), ("TEXCOORD1".into(), 8, "f32".into(), 2), ("TEXCOORD2".into(), 16, "f16".into(), 2), ("TEXCOORD3".into(), 20, "f16".into(), 2), ("TEXCOORD4".into(), 24, "f16".into(), 2), ("TEXCOORD5".into(), 28, "f16".into(), 2)],
            ib32: false,
            hash: Default::default(),
            copies: Vec::new(),
            default: true,
            optional: false,
            ..Default::default()
        };
        assert_eq!(uv_layout(Some(&c), 32), ((4, true), Some(0)));
        // the same channels with halves widened
        assert_eq!(uv_layout(Some(&c), 52), ((4, false), Some(0)));
        assert_eq!(uv_layout(None, 20), ((4, true), Some(0)));
    }

    #[test]
    fn a_blend_buffer_of_another_count_is_not_the_meshs() {
        // EvelynSplice's body: 16322 vertices skinned by the mod's compute pass, drawn with the game's 113351-vertex
        // blend buffer still at vb2
        assert!(foreign_blend((16322 * 40, 40, 0), Some((16322 * 24, 24, 0)), Some((113351 * 32, 32, 0))));
        // a mod's own buffers, one count
        assert!(!foreign_blend((2558 * 40, 40, 0), Some((2558 * 48, 48, 0)), Some((2558 * 32, 32, 0))));
        // a buffer shared by several meshes (read from an offset), or positions of a count the texcoords do not share:
        // not judged
        assert!(!foreign_blend((100 * 40, 40, 0), Some((100 * 24, 24, 0)), Some((300 * 32, 32, 3200))));
        assert!(!foreign_blend((150 * 40, 40, 0), Some((100 * 24, 24, 0)), Some((300 * 32, 32, 0))));
        assert!(!foreign_blend((100 * 40, 40, 0), None, Some((300 * 32, 32, 0))));
    }

    #[test]
    fn weights_come_from_the_skinning_pass_when_it_bound_its_own() {
        let draw = |extra: &str| -> CapDraw { serde_json::from_str(&format!(r#"{{"host_draw":0,"indexed":true,"count":3,"start":0,"base":0,"vb":[[1,40,0],[2,8,0],[3,32,0]],"ib":null,"ps":[],"color":true{extra}}}"#)).unwrap() };
        // an older export: its blend buffer (7) bound in the skinning pass only, the game's (3) left at vb2
        assert_eq!(blend_stream(&draw(r#","skin_blend":[7,32,64]"#)), Some((7, 32, 64)));
        // the usual case: the helper records none, vb2 holds the weights
        assert_eq!(blend_stream(&draw("")), Some((3, 32, 0)));
    }

    #[test]
    fn a_skip_on_any_buffer_of_the_mesh_is_a_redraw() {
        // (the mod's sections: a whole body skipped and redrawn on its blend buffer's hash, the hair's first submesh
        // redrawn on its index buffer)
        let comp = |ib: &str| Comp { hash: crate::replay::table::Hashes { ib: ib.into(), position_vb: format!("{ib}p"), blend_vb: Some(format!("{ib}b")), ..Default::default() }, ..Default::default() };
        let r: std::collections::HashSet<(String, Option<u32>)> = [("3ee01622b".to_string(), None), ("d7f5ad00".to_string(), Some(0))].into_iter().collect();
        assert!(redraws(&comp("3ee01622"), 0, &r) && redraws(&comp("3ee01622"), 9000, &r));
        assert!(redraws(&comp("d7f5ad00"), 0, &r));
        // another submesh of the hair, and a mesh no section draws over, were only hidden
        assert!(!redraws(&comp("d7f5ad00"), 15927, &r));
        assert!(!redraws(&comp("869976a3"), 0, &r));
    }
}
