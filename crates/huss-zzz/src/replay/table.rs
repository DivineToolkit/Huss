//! An agent's game draw table, built from the user's own game files (no per-agent values): what the game draws for
//! the character, with every buffer exactly as the game creates it, so XXMI hashes it as in game.
//!
//! The game's files are read with AnimeStudio (the reader Huss already uses for rigs, see `extract`):
//! - Mesh (Raw): Unity `m_VertexData`. Its streams are the game's vertex buffers: stream 0 the position buffer
//!   (position, normal, tangent: 40 bytes), the stream holding COLOR/TEXCOORD the texcoord buffer as stored, and the
//!   BLENDWEIGHT stream the blend buffer as stored.
//! - Mesh (JSON): indices, submeshes (first index and count per draw) and blendshapes.
//! - SkinnedMeshRenderer (JSON): which material each submesh uses, and whether the renderer drives blendshapes.
//! - Material (JSON): the texture on each shader property. Texture2D (Raw): the header, for the texture's D3D11 desc.
//! - Texture2D (PNG): the picture, for the model Huss shows.
//!
//! Buffer descs (verified against XXMI and an in-game capture, spike S1): IB DEFAULT/INDEX; position VB
//! DEFAULT/VB|SRV|UAV with data; a mesh whose renderer drives blendshapes has a DYNAMIC position VB (CPU write, no
//! data) and its texcoord channels widened to float32; the skinned output VB DEFAULT/VB|SRV|SO, no data, verts*40.
//!
//! The game ships several copies of a renderer's mesh (prefab, LOD-group blocks, SeparateMesh loader copies, UI and
//! cutscene copies; `zzz_mesh_copies.json`). Each block is read on its own (a joint read keeps one mesh per name), and
//! each distinct copy is a variant of its renderer; static copies (interleaved, no bones) are left out. The replay
//! draws the copy whose hashes the mod names, else the renderer's `default` copy (`choose_default`). Weapons come from
//! their SeparateMesh copies; an agent's other `<prefix>_*` meshes (outfit parts) are `optional`, drawn only when a mod
//! hooks them, and their pictures are read only then (`ensure_textures`). Rules from spike S3 (research/S3-render.md).

use super::prefab;
use crate::extract::{self, Entry};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Bumped when the table's content or layout changes: older tables are built again.
pub const TABLE_VERSION: u32 = 6;

const COPIES: &str = include_str!("../zzz_mesh_copies.json");

/// Shader family -> {material texture property: pixel shader slot}. The same for every agent's materials of that
/// family (from the in-game capture and the asset repo's role dumps). A family is chosen by which properties the
/// material has, not by agent.
pub const STANDARD_SLOTS: [(&str, u32); 4] = [("_MainTex", 3), ("_LightTex", 4), ("_OtherDataTex", 5), ("_OtherDataTex2", 6)];
pub const FACE_SLOTS: [(&str, u32); 2] = [("_MainTex", 3), ("_LightTex", 4)];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Hashes {
    pub ib: String,
    pub position_vb: String,
    pub texcoord_vb: String,
    pub blend_vb: Option<String>,
    pub draw_vb: String,
    /// A mesh whose renderer drives blendshapes: its shape deltas (the face pass's cs-t0, unique to the mesh copy)
    /// and its base positions (the copy source of the pass).
    #[serde(default)]
    pub shape_deltas: Option<String>,
    #[serde(default)]
    pub shape_base: Option<String>,
    /// The bone palette (vs-t0 of the skin pass): it depends on the bone count alone, so many meshes share it and it
    /// does not pick a copy.
    #[serde(default)]
    pub bones: Option<String>,
}

impl Hashes {
    /// The hashes that tell one mesh copy from another (a mod naming one of them picks that copy).
    pub fn all(&self) -> impl Iterator<Item = &str> {
        [Some(&self.ib), Some(&self.position_vb), Some(&self.texcoord_vb), self.blend_vb.as_ref(), Some(&self.draw_vb), self.shape_deltas.as_ref(), self.shape_base.as_ref()].into_iter().flatten().map(|s| s.as_str())
    }
}

/// One blendshape channel of a mesh (Unity `m_Shapes.channels`): its name hash (crc32 of the name, the key a clip's
/// `blendShape.*` curve uses), its first frame in `shape_frames` and its frame count.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ShapeChannel {
    pub hash: u32,
    pub frame: u32,
    pub frames: u32,
}

/// One texcoord channel of the game's layout: (semantic, byte offset, format, components).
pub type Channel = (String, u32, String, u32);

/// One vertex/index buffer set the game creates (one copy of a renderer's mesh).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Comp {
    /// Unique: the renderer, or `renderer@blk` for another copy.
    pub name: String,
    /// The renderer it is a copy of.
    pub group: String,
    pub asset: String,
    pub vertices: u32,
    pub dynamic: bool,
    pub tex_stride: u32,
    pub blend_stride: u32,
    pub layout: Vec<Channel>,
    pub ib32: bool,
    pub hash: Hashes,
    /// The blocks that hold this copy (the same buffers in several blocks are one comp).
    #[serde(default)]
    pub copies: Vec<CopyInfo>,
    /// The copy the game binds with no mod saying otherwise.
    #[serde(default)]
    pub default: bool,
    /// An outfit part or extra weapon: drawn only when a mod hooks it.
    #[serde(default)]
    pub optional: bool,
    /// The renderer's bone count (`m_BoneNameHashes`; at least 1): the skin pass's palette has 3 float4 rows each.
    #[serde(default)]
    pub bones: u32,
    /// BLENDWEIGHT / BLENDINDICES of the blend buffer as stored (semantic, offset, format, components): which of the
    /// game's skinning shaders draws it (4, 2 or 1 bones per vertex).
    #[serde(default)]
    pub blend_layout: Vec<Channel>,
    /// A renderer that drives blendshapes: each shape frame's (first delta, delta count) in `<comp>_shapes.bin`, the
    /// channels, and each frame's full weight.
    #[serde(default)]
    pub shape_frames: Vec<[u32; 2]>,
    #[serde(default)]
    pub shape_channels: Vec<ShapeChannel>,
    #[serde(default)]
    pub shape_full: Vec<f32>,
}

/// Where one copy of a mesh lives.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CopyInfo {
    pub blk: String,
    /// The copy the agent's rig names.
    pub rig: bool,
    /// Its block also holds `<mesh>_LOD1` (the in-game LODGroup set).
    pub lod_group: bool,
    pub optional: bool,
    /// The copy the agent's runtime prefab draws (`prefab`).
    #[serde(default)]
    pub prefab: bool,
}

/// One colour draw of the game: a submesh with its material's textures in the family's slots.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Draw {
    pub comp: String,
    pub sub: u32,
    pub first: u32,
    pub count: u32,
    pub material: Option<String>,
    /// "standard", "face", or None (a material of neither family: drawn without colour writes).
    pub family: Option<String>,
    /// slot -> texture name.
    pub slots: BTreeMap<u32, String>,
    /// The game's VS and PS for its material (3DMigoto hashes; the bytecode is in `gamefiles::shader_file`).
    #[serde(default)]
    pub vs: Option<String>,
    #[serde(default)]
    pub ps: Option<String>,
    /// The material's exact keyword variant (else its shader's base variant).
    #[serde(default)]
    pub shader_exact: bool,
}

/// A texture the game binds, with its exact D3D11 desc.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tex {
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub unity_format: i32,
    pub srgb: bool,
    /// DXGI_FORMAT as the game creates it.
    pub dxgi: u32,
    /// Its picture (`tex/<name>.png`, top row first like a mod's), when it was read.
    pub png: Option<String>,
    /// The game's texels (full mip chain in `dxgi`, as the game uploads them; `.z`: zlib), relative to the table: the
    /// replay creates the texture with them, so texture-hash overrides match (see `gamefiles`).
    #[serde(default)]
    pub raw: Option<String>,
    /// XXMI's hash of the texture as the game creates it, and with the game's half texture quality (mip 0 dropped).
    #[serde(default)]
    pub hash: Option<String>,
    #[serde(default)]
    pub hash_half: Option<String>,
    /// Created with no data and filled afterwards (RGB24): its hash is the desc alone.
    #[serde(default)]
    pub empty: bool,
}

impl Tex {
    /// The texture as the replay helper creates it: at half quality when `half` (and it has mips to drop).
    pub fn scene_json(&self, name: &str, dir: &Path, half: bool) -> serde_json::Value {
        let half = half && self.mips > 1 && self.hash_half.is_some();
        serde_json::json!({ "name": name, "width": self.width, "height": self.height, "mips": self.mips, "dxgi": self.dxgi,
            "raw": self.raw.as_ref().map(|r| dir.join(r)), "empty": self.empty, "half": half })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Table {
    pub version: u32,
    pub agent: String,
    pub comps: Vec<Comp>,
    pub draws: Vec<Draw>,
    pub textures: BTreeMap<String, Tex>,
    /// Renderers left out, with why (unskinned interleaved meshes and the like).
    pub skipped: Vec<(String, String)>,
    /// Which `gamefiles::EXTRAS_VERSION` added the game's texels and shaders (0: none yet).
    #[serde(default)]
    pub extras: u32,
}

impl Table {
    pub fn load(dir: &Path) -> Option<Table> {
        let t: Table = serde_json::from_slice(&std::fs::read(dir.join("table.json")).ok()?).ok()?;
        (t.version == TABLE_VERSION).then_some(t)
    }

    /// A buffer file of a comp: `pos`, `tex`, `blend` or `ib`.
    pub fn bin(dir: &Path, comp: &str, kind: &str) -> PathBuf {
        dir.join("bin").join(format!("{}_{kind}.bin", file_safe(comp)))
    }
}

fn file_safe(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '@' | '.') { c } else { '_' }).collect()
}

// ------------------------------------------------------------------ 3DMigoto buffer hash

fn crc32c_table() -> &'static [u32; 256] {
    static T: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, e) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { (c >> 1) ^ 0x82F6_3B78 } else { c >> 1 };
            }
            *e = c;
        }
        t
    })
}

pub fn crc32c(seed: u32, data: &[u8]) -> u32 {
    let t = crc32c_table();
    let mut crc = seed ^ 0xFFFF_FFFF;
    for &b in data {
        crc = t[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

/// The hash XXMI gives a buffer: crc32c of its initial data (none: 0), then of its D3D11_BUFFER_DESC.
pub fn buffer_hash(data: Option<&[u8]>, byte_width: u32, usage: u32, bind: u32, cpu: u32) -> String {
    buffer_hash_ex(data, byte_width, usage, bind, cpu, 0, 0)
}

/// `buffer_hash` with the desc's MiscFlags and StructureByteStride (structured buffers).
pub fn buffer_hash_ex(data: Option<&[u8]>, byte_width: u32, usage: u32, bind: u32, cpu: u32, misc: u32, stride: u32) -> String {
    let seed = data.map_or(0, |d| crc32c(0, d));
    let mut desc = Vec::with_capacity(24);
    for v in [byte_width, usage, bind, cpu, misc, stride] {
        desc.extend_from_slice(&v.to_le_bytes());
    }
    format!("{:08x}", crc32c(seed, &desc))
}

// ------------------------------------------------------------------ Unity data

/// Unity vertex channel formats: (name, bytes per component).
fn vfmt(f: u8) -> Option<(&'static str, u32)> {
    Some(match f {
        0 => ("f32", 4),
        1 => ("f16", 2),
        2 => ("unorm8", 1),
        3 => ("snorm8", 1),
        4 => ("unorm16", 2),
        5 => ("snorm16", 2),
        6 => ("uint8", 1),
        7 => ("sint8", 1),
        8 => ("uint16", 2),
        9 => ("sint16", 2),
        10 => ("uint32", 4),
        11 => ("sint32", 4),
        _ => return None,
    })
}

/// (stream, offset, format, dimension) for POSITION, NORMAL, TANGENT, COLOR, TEXCOORD0-7, BLENDWEIGHT, BLENDINDICES.
type Chan = [u8; 4];

pub(crate) struct VertexData {
    pub count: u32,
    pub channels: [Chan; 14],
    /// stream -> (stride, bytes)
    pub streams: BTreeMap<u8, (u32, Vec<u8>)>,
}

/// Finds `m_VertexData` in a raw Unity Mesh object: u32 vertex count, u32 channel count (14), 14 channels of
/// (stream, offset, format, dimension), u32 data size, data; streams start 16-byte aligned.
pub(crate) fn parse_vertex_data(raw: &[u8], vcount: u32) -> Result<VertexData, String> {
    let u32_at = |o: usize| u32::from_le_bytes(raw[o..o + 4].try_into().unwrap());
    let key = 14u32.to_le_bytes();
    let mut pos = 4;
    loop {
        let Some(f) = raw[pos..].windows(4).position(|w| w == key) else { return Err("vertex data not found".into()) };
        let i = pos + f - 4;
        pos = i + 5;
        if i + 68 > raw.len() || u32_at(i) != vcount || vcount == 0 {
            continue;
        }
        let mut ch = [[0u8; 4]; 14];
        for (k, c) in ch.iter_mut().enumerate() {
            c.copy_from_slice(&raw[i + 8 + 4 * k..i + 12 + 4 * k]);
        }
        if !ch.iter().all(|c| vfmt(c[2]).is_some() && c[3] <= 4) || ch[0][3] != 3 {
            continue;
        }
        let size = u32_at(i + 8 + 56) as usize;
        let stride = |s: u8| ch.iter().filter(|c| c[0] == s && c[3] > 0).map(|c| c[1] as u32 + vfmt(c[2]).unwrap().1 * c[3] as u32).max().unwrap_or(0);
        let sids: BTreeSet<u8> = ch.iter().filter(|c| c[3] > 0).map(|c| c[0]).collect();
        let mut tot = 0usize;
        for &s in &sids {
            tot = ((tot + 15) & !15) + stride(s) as usize * vcount as usize;
        }
        if size == 0 || i + 68 + size > raw.len() || !(tot <= size && size <= tot + 64) {
            continue;
        }
        let data = &raw[i + 68..i + 68 + size];
        let mut streams = BTreeMap::new();
        let mut off = 0usize;
        for &s in &sids {
            let st = stride(s);
            off = (off + 15) & !15;
            let n = st as usize * vcount as usize;
            streams.insert(s, (st, data[off..off + n].to_vec()));
            off += n;
        }
        return Ok(VertexData { count: vcount, channels: ch, streams });
    }
}

/// Unity TextureFormat -> (DXGI linear, DXGI sRGB). RGB24 is uploaded as RGBA8 (D3D11 has no 24-bit format).
fn dxgi_of(ufmt: i32) -> Option<(u32, u32)> {
    Some(match ufmt {
        25 => (98, 99),
        24 => (95, 95),
        10 => (71, 72),
        12 => (77, 78),
        26 => (80, 80),
        27 => (83, 83),
        3 | 4 => (28, 29),
        // crunched DXT1 / DXT5: the game unpacks them to BC1 / BC3
        28 => (71, 72),
        29 => (77, 78),
        5 => (87, 91),
        17 => (10, 10),
        20 => (2, 2),
        1 => (65, 65),
        63 => (61, 61),
        _ => return None,
    })
}

/// The header of a raw Texture2D object: width, height, Unity format, mips, sRGB.
fn tex_header(raw: &[u8]) -> Option<(u32, u32, i32, u32, bool)> {
    let i32_at = |o: usize| raw.get(o..o + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap()));
    let n = i32_at(0)? as usize;
    let o = ((4 + n + 3) & !3) + 8;
    let (w, h, fmt, mips) = (i32_at(o)?, i32_at(o + 4)?, i32_at(o + 12)?, i32_at(o + 16)?);
    // colour space: after m_ImageCount = 1, m_TextureDimension = 2 and the six TextureSettings words, the lightmap
    // format, then the colour space (layout of this game's files)
    let mark: Vec<u8> = [1i32.to_le_bytes(), 2i32.to_le_bytes()].concat();
    let j = raw.get(o + 20..)?.windows(8).position(|w| w == mark.as_slice()).map(|p| p + o + 20);
    let cs = j.and_then(|j| i32_at(j + 8 + 24 + 4)).unwrap_or(0);
    Some((w.max(0) as u32, h.max(0) as u32, fmt, mips.max(1) as u32, cs == 1))
}

pub(crate) fn half_to_f32(h: u16) -> f32 {
    let s = ((h >> 15) & 1) as u32;
    let e = ((h >> 10) & 0x1f) as u32;
    let m = (h & 0x3ff) as u32;
    let bits = if e == 0 {
        if m == 0 {
            s << 31
        } else {
            // subnormal
            let mut e2 = 127 - 15 + 1;
            let mut m2 = m;
            while m2 & 0x400 == 0 {
                m2 <<= 1;
                e2 -= 1;
            }
            (s << 31) | ((e2 as u32) << 23) | ((m2 & 0x3ff) << 13)
        }
    } else if e == 31 {
        (s << 31) | 0x7f80_0000 | (m << 13)
    } else {
        (s << 31) | ((e + 127 - 15) << 23) | (m << 13)
    };
    f32::from_bits(bits)
}

// ------------------------------------------------------------------ build

/// Where the replay keeps its work: `HUSS_REPLAY_CACHE`, else `zzz\replay` in Huss's cache.
pub fn replay_dir() -> PathBuf {
    std::env::var_os("HUSS_REPLAY_CACHE").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::library::cache_dir().join("replay"))
}

pub fn table_dir(agent: &str) -> PathBuf {
    replay_dir().join("tables").join(agent)
}

/// Whether Huss can build a draw table for `agent` here.
pub fn can_build(agent: &str) -> bool {
    extract::can_extract(agent)
}

/// The outfit (or base) of `agent` a mod is for, when Huss took the wrong one: the mod draws over optional renderers
/// of `table` (agent's: the base's body an outfit's prefab still lists), and another outfit of the same agent draws
/// more of what the mod draws over as its own (the parts they share, like the hair, count for both). `drawn`: the
/// index buffer hashes the mod draws over. That agent, its table built; None to keep `agent`.
pub fn outfit_for(agent: &str, table: &Table, drawn: &std::collections::HashSet<String>, step: &dyn Fn(&str)) -> Option<String> {
    let own = |t: &Table| t.comps.iter().filter(|c| !c.optional && drawn.contains(&c.hash.ib)).map(|c| c.hash.ib.as_str()).collect::<BTreeSet<_>>().len();
    if !table.comps.iter().any(|c| c.optional && drawn.contains(&c.hash.ib)) {
        return None;
    }
    let mine = own(table);
    let e = extract::entry(agent)?;
    let base = e.base.clone().unwrap_or_else(|| e.avatar.clone());
    let mut best: Option<(usize, &str)> = None;
    for (k, o) in extract::entries() {
        if k == agent || (o.avatar != base && o.base.as_deref() != Some(base.as_str())) || (!can_build(k) && Table::load(&table_dir(k)).is_none()) {
            continue;
        }
        let Ok(dir) = ensure(k, step) else { continue };
        let Some(t) = Table::load(&dir) else { continue };
        let n = own(&t);
        if n > mine && best.is_none_or(|b| n > b.0) {
            best = Some((n, k));
        }
    }
    best.map(|b| b.1.to_string())
}

/// The agent's table, built (once) from the game files when it is not there. Returns its folder.
pub fn ensure(agent: &str, step: &dyn Fn(&str)) -> Result<PathBuf, String> {
    let dir = table_dir(agent);
    if let Some(t) = Table::load(&dir) {
        if t.extras < super::gamefiles::EXTRAS_VERSION && can_build(agent) {
            // a table from before the game's texels and shaders were read: those only
            if let Err(e) = add_extras(agent, &dir, t, step) {
                super::note(&format!("{agent}: the game's textures and shaders were not read: {e}"));
            }
        }
        return Ok(dir);
    }
    build(agent, &dir, step)?;
    Ok(dir)
}

/// The game files a table reads, staged into folders under `work`: first the runtime prefab's materials and every
/// texture they name, each from where the game reads it (a patch block over the base one), then the rig lists' files
/// not already there (outfit parts and mesh copies the prefab does not draw, the face's light and shadow maps). Kept
/// in two folders so an older copy of an asset in a stale block never stands in for the patched one.
fn stage_agent(agent: &str, work: &Path) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let e: &Entry = extract::entry(agent).ok_or_else(|| format!("Huss does not know where {agent} is in the game files yet."))?;
    let blocks = extract::game_blocks().ok_or("Zenless Zone Zero is not installed where Huss can find it.")?;
    let mut legacy: BTreeSet<&str> = e.model.iter().map(|s| s.as_str()).collect();
    legacy.extend(e.meshes.values().map(|v| v.split_once('|').map_or(v.as_str(), |(f, _)| f)));
    legacy.extend(e.material_files.iter().map(|s| s.as_str()));
    legacy.extend(e.materials.keys().map(|s| s.as_str()));
    legacy.extend(e.textures.values().map(|(_, b)| b.as_str()));
    // the files this install has (an older index may name one the game no longer ships)
    legacy.retain(|f| prefab::has_block(&blocks, f));
    let mut dirs = Vec::new();
    if let Some(p) = prefab::entry(agent) {
        let mut pf: BTreeSet<&str> = p.renderers.iter().flat_map(|r| r.materials.iter().map(|m| m.blk.as_str())).collect();
        pf.extend(p.textures.values().map(|(_, b)| b.as_str()));
        pf.retain(|f| prefab::has_block(&blocks, f));
        legacy.retain(|f| !pf.contains(f));
        let d = work.join("in");
        prefab::stage(&blocks, &pf, &d)?;
        dirs.push(d);
    }
    let d = work.join("in_rig");
    prefab::stage(&blocks, &legacy, &d)?;
    dirs.push(d);
    Ok((blocks, dirs))
}

/// Adds the game's texels and shaders to a table built without them.
fn add_extras(agent: &str, dir: &Path, mut table: Table, step: &dyn Fn(&str)) -> Result<(), String> {
    let t0 = std::time::Instant::now();
    step(&format!("Reading {agent}'s textures and shaders from the game (once)"));
    let work = replay_dir().join("work").join(format!("{agent}-extras"));
    let _ = std::fs::remove_dir_all(&work);
    let r = stage_agent(agent, &work).and_then(|(blocks, inputs)| super::gamefiles::compute(&table, dir, &inputs, &work, &blocks));
    let _ = std::fs::remove_dir_all(&work);
    r?.apply(&mut table);
    std::fs::write(dir.join("table.json"), serde_json::to_vec_pretty(&table).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", dir.display()))?;
    super::note(&format!("{agent}: the game's textures and shaders read in {} ms", t0.elapsed().as_millis()));
    Ok(())
}

/// One copy of a renderer's mesh in the game (zzz_mesh_copies.json).
#[derive(Debug, Clone, Deserialize)]
struct CopyRow {
    r: String,
    a: String,
    b: String,
    rig: bool,
    lod: bool,
    opt: bool,
    /// The runtime prefab's copy (not in the file: set when the table is built).
    #[serde(default)]
    prefab: bool,
}

fn copies_of(agent: &str) -> Vec<CopyRow> {
    #[derive(Deserialize)]
    struct C {
        agents: HashMap<String, Vec<CopyRow>>,
    }
    static I: std::sync::OnceLock<C> = std::sync::OnceLock::new();
    I.get_or_init(|| serde_json::from_str(COPIES).expect("zzz_mesh_copies.json")).agents.get(agent).cloned().unwrap_or_default()
}

/// Which copy of one renderer's mesh the game binds when no mod says otherwise: the one its runtime prefab names
/// (`prefab`) when that copy is a patch. Otherwise (rule fitted on the asset repo's game dumps, spike S3): only full copies (texcoord stride
/// 16 B or more, and blendshapes when another copy has them); a LOD-group copy wins, unless it has exactly the rig
/// copy's vertex count (the same model re-packed: then the rig's prefab copy); then the rig's copy.
fn choose_default(cs: &[&Comp], lod_blocks: &BTreeSet<String>) -> usize {
    // the prefab's copy when it is a patch (the game loads it over the older copies); otherwise the prefab can be
    // another mode's (Belle's fighting prefab vs the copy the game draws in town, which mods hook: capture S4)
    if let Some(i) = cs.iter().position(|c| c.copies.iter().any(|i| i.prefab && super::prefab::is_patch(&i.blk))) {
        return i;
    }
    let anydyn = cs.iter().any(|c| c.dynamic);
    let full = |c: &Comp| c.tex_stride >= 16 && (c.dynamic || !anydyn);
    let rigv: BTreeSet<u32> = cs.iter().filter(|c| c.copies.iter().any(|i| i.rig) && full(c)).map(|c| c.vertices).collect();
    let score = |c: &Comp| {
        let lod = c.copies.iter().any(|i| i.lod_group || lod_blocks.contains(&i.blk));
        let rig = c.copies.iter().any(|i| i.rig);
        (full(c), lod && !(!rigv.is_empty() && rigv.contains(&c.vertices) && !rig), rig, lod)
    };
    // the first of the best (as Python's max)
    let mut best = 0;
    for i in 1..cs.len() {
        if score(cs[i]) > score(cs[best]) {
            best = i;
        }
    }
    best
}

fn read_json(p: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// The JSON objects AnimeStudio wrote of one type, by file name order (a name exported twice: the first).
fn exported(dir: &Path, ty: &str) -> Vec<(PathBuf, serde_json::Value)> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir.join(ty)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    files.into_iter().filter_map(|p| read_json(&p).map(|v| (p, v))).collect()
}

fn alt(names: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let v: Vec<String> = names.into_iter().map(|n| extract::exact(n.as_ref())).collect();
    format!("^({})$", v.join("|"))
}

fn num(v: &serde_json::Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

/// The bones of a mesh copy (Mesh JSON): (Unity path hash, bind pose as 3x4 rows), at least one (identity).
pub(crate) fn bones_of(mj: &serde_json::Value) -> Vec<(u32, [f32; 12])> {
    let hashes: Vec<u32> = mj["m_BoneNameHashes"].as_array().map(|a| a.iter().filter_map(|x| num(x).map(|v| v as u32)).collect()).unwrap_or_default();
    let binds: Vec<[f32; 12]> = mj["m_BindPose"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|m| {
                    // AnimeStudio names Matrix4x4 fields M<col><row>
                    let mut r = [0f32; 12];
                    for row in 0..3 {
                        for col in 0..4 {
                            r[row * 4 + col] = num(&m[format!("M{col}{row}")]).unwrap_or(if col == row { 1.0 } else { 0.0 }) as f32;
                        }
                    }
                    r
                })
                .collect()
        })
        .unwrap_or_default();
    let ident = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let mut out: Vec<(u32, [f32; 12])> = hashes.iter().enumerate().map(|(i, h)| (*h, binds.get(i).copied().unwrap_or(ident))).collect();
    if out.is_empty() {
        out.push((0, ident));
    }
    out
}

/// A mesh copy's blendshapes (Mesh JSON `m_Shapes`): the deltas as the game uploads them for its blendshape pass
/// (`{uint index; float3 position, normal, tangent}`, 40 bytes each), the frames as (first delta, count), the
/// channels and each frame's full weight. None when it has none.
#[allow(clippy::type_complexity)]
pub(crate) fn shapes_of(mj: &serde_json::Value) -> Option<(Vec<u8>, Vec<[u32; 2]>, Vec<ShapeChannel>, Vec<f32>)> {
    let s = &mj["m_Shapes"];
    let verts = s["vertices"].as_array().filter(|v| !v.is_empty())?;
    let mut d = Vec::with_capacity(verts.len() * 40);
    let f3 = |d: &mut Vec<u8>, v: &serde_json::Value| {
        for k in ["X", "Y", "Z"] {
            d.extend_from_slice(&(num(&v[k]).unwrap_or(0.0) as f32).to_le_bytes());
        }
    };
    for v in verts {
        d.extend_from_slice(&(num(&v["index"]).unwrap_or(0.0) as u32).to_le_bytes());
        f3(&mut d, &v["vertex"]);
        f3(&mut d, &v["normal"]);
        f3(&mut d, &v["tangent"]);
    }
    let frames: Vec<[u32; 2]> = s["shapes"].as_array().map(|a| a.iter().map(|x| [num(&x["firstVertex"]).unwrap_or(0.0) as u32, num(&x["vertexCount"]).unwrap_or(0.0) as u32]).collect()).unwrap_or_default();
    let channels: Vec<ShapeChannel> = s["channels"]
        .as_array()
        .map(|a| a.iter().map(|x| ShapeChannel { hash: num(&x["nameHash"]).unwrap_or(0.0) as u32, frame: num(&x["frameIndex"]).unwrap_or(0.0) as u32, frames: num(&x["frameCount"]).unwrap_or(0.0) as u32 }).collect())
        .unwrap_or_default();
    let full: Vec<f32> = s["fullWeights"].as_array().map(|a| a.iter().map(|x| num(x).unwrap_or(100.0) as f32).collect()).unwrap_or_default();
    Some((d, frames, channels, full))
}

/// Of the material lists the SkinnedMeshRenderers of one renderer carry (with how many carry each), the game's: only
/// lists of character materials (each has a colour or data map) count, so effect clones (`Eff_*` with neither) never
/// outvote the real one; the most common of those (a tie: the first seen), else the most common of all.
fn pick_materials(lists: &[(Vec<String>, u32)], mats: &HashMap<String, HashMap<String, i64>>) -> Vec<String> {
    let real = |l: &Vec<String>| l.iter().all(|m| mats.get(m).is_some_and(|t| t.contains_key("_MainTex") || t.contains_key("_OtherDataTex")));
    let best = |pool: Vec<&(Vec<String>, u32)>| {
        let top = pool.iter().map(|x| x.1).max()?;
        pool.into_iter().find(|x| x.1 == top).map(|x| x.0.clone())
    };
    best(lists.iter().filter(|x| real(&x.0)).collect()).or_else(|| best(lists.iter().collect())).unwrap_or_default()
}

fn empty_dir(d: &Path) -> bool {
    std::fs::read_dir(d).map_or(true, |mut r| r.next().is_none())
}

/// Builds `agent`'s table into `dir`.
pub fn build(agent: &str, dir: &Path, step: &dyn Fn(&str)) -> Result<(), String> {
    let t0 = std::time::Instant::now();
    let e: &Entry = extract::entry(agent).ok_or_else(|| format!("Huss does not know where {agent} is in the game files yet."))?;
    let exe = extract::tool(step)?;
    step(&format!("Reading what the game draws for {agent} (once)"));
    let work = replay_dir().join("work").join(agent);
    let _ = std::fs::remove_dir_all(&work);
    let (blocks, inputs) = stage_agent(agent, &work)?;
    let mut notes: Vec<(String, String)> = Vec::new();
    if let (Some(have), true) = (prefab::game_revision(&blocks), prefab::entry(agent).is_some())
        && have != prefab::index().revision
    {
        notes.push(("prefab".into(), format!("the game's data revision is {have}, the prefab index was made from {}", prefab::index().revision)));
    }
    // renderer -> its mesh asset (weapons and optional renderers: named as their renderer)
    let mut assets: BTreeMap<String, String> = e.meshes.iter().map(|(r, v)| (r.clone(), v.split_once('|').map_or(r.clone(), |(_, a)| a.to_string()))).collect();
    let rig_blk: BTreeMap<&str, &str> = e.meshes.iter().map(|(r, v)| (r.as_str(), v.split_once('|').map_or(v.as_str(), |(f, _)| f))).collect();
    let all_copies = copies_of(agent);
    let known: std::collections::HashSet<String> = e.meshes.keys().cloned().chain(all_copies.iter().map(|c| c.r.clone())).collect();
    let mut copies: Vec<CopyRow> = all_copies.into_iter().filter(|c| prefab::has_block(&blocks, &c.b)).collect();
    // an index older than the rig list: the rig's own copies at least
    for (r, a) in &assets {
        if let Some(b) = rig_blk.get(r.as_str())
            && !copies.iter().any(|c| &c.r == r && c.b == *b)
        {
            copies.push(CopyRow { r: r.clone(), a: a.clone(), b: b.to_string(), rig: true, lod: false, opt: false, prefab: false });
        }
    }
    // the runtime prefab: its exact copy of each renderer, on or off as the game has it; the renderers it does not
    // draw only when a mod draws them; its materials per renderer
    let mut prefab_mats: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(p) = prefab::entry(agent) {
        let own = prefab::own_renderers(p, &known);
        let on: HashMap<&str, bool> = own.iter().map(|r| (r.go.as_str(), p.drawn(r))).collect();
        for c in &mut copies {
            c.opt |= !on.get(c.r.as_str()).copied().unwrap_or(false);
        }
        for r in &own {
            if !prefab::has_block(&blocks, &r.mesh_blk) {
                notes.push((r.go.clone(), format!("prefab mesh block {} missing", r.mesh_blk)));
                continue;
            }
            match copies.iter_mut().find(|c| c.r == r.go && c.b == r.mesh_blk && c.a == r.mesh) {
                Some(c) => c.prefab = true,
                None => copies.push(CopyRow { r: r.go.clone(), a: r.mesh.clone(), b: r.mesh_blk.clone(), rig: false, lod: false, opt: !p.drawn(r), prefab: true }),
            }
            prefab_mats.insert(r.go.clone(), r.materials.iter().map(|m| m.name.clone()).collect());
        }
    }
    for c in &copies {
        assets.entry(c.r.clone()).or_insert_with(|| c.r.clone());
    }
    // each block read on its own
    let mut by_blk: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for c in &copies {
        by_blk.entry(c.b.as_str()).or_default().insert(c.a.as_str());
    }
    let o = |n: &str| work.join(n);
    let runs: Vec<(PathBuf, PathBuf, Vec<String>)> = {
        let mut v = Vec::new();
        for (i, inp) in inputs.iter().enumerate() {
            v.push((inp.clone(), o(&format!("map{i}")), vec!["--map_op".into(), "AssetMap".into(), "--map_type".into(), "JSON".into()]));
            v.push((inp.clone(), o(&format!("mat{i}")), vec!["--types".into(), "Material".into(), "--export_type".into(), "JSON".into()]));
            v.push((inp.clone(), o(&format!("smr{i}")), vec!["--types".into(), "SkinnedMeshRenderer".into(), "--export_type".into(), "JSON".into()]));
            v.push((inp.clone(), o(&format!("texraw{i}")), vec!["--types".into(), "Texture2D".into(), "--export_type".into(), "Raw".into()]));
        }
        for (blk, names) in &by_blk {
            let vin = work.join("var").join(blk).join("in");
            let _ = std::fs::create_dir_all(&vin);
            let from = prefab::block_path(&blocks, blk);
            std::fs::copy(&from, vin.join(format!("{blk}.blk"))).map_err(|e| format!("{}: {e}", from.display()))?;
            let rx = alt(names);
            v.push((vin.clone(), work.join("var").join(blk).join("raw"), vec!["--types".into(), "Mesh".into(), "--names".into(), rx.clone(), "--export_type".into(), "Raw".into()]));
            v.push((vin, work.join("var").join(blk).join("json"), vec!["--types".into(), "Mesh".into(), "--names".into(), rx, "--export_type".into(), "JSON".into()]));
        }
        v
    };
    // a few at a time (one per core, up to 10: each run is one AnimeStudio process)
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let workers = std::thread::available_parallelism().map_or(6, |n| n.get()).clamp(6, 10);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let Some((input, output, args)) = runs.get(i) else { break };
                // an empty folder (every file already in the first): nothing to read
                if empty_dir(input) {
                    continue;
                }
                let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
                if let Err(err) = extract::run_args(&exe, input, output, &a) {
                    failed.lock().unwrap().get_or_insert(err);
                }
            });
        }
    });
    if let Some(err) = failed.into_inner().unwrap() {
        return Err(err);
    }
    let t_read = t0.elapsed().as_secs_f32();
    // PathID -> asset name: the prefab index's textures (game-wide), then each staged folder's own (the first wins)
    let mut by_pid: HashMap<i64, String> = HashMap::new();
    if let Some(p) = prefab::entry(agent) {
        for (id, (n, _)) in &p.textures {
            if let Ok(id) = id.parse() {
                by_pid.insert(id, n.clone());
            }
        }
    }
    let mut any_map = false;
    for i in 0..inputs.len() {
        let Some(map) = read_json(&o(&format!("map{i}")).join("assets_map.json")) else { continue };
        any_map = true;
        for a in map["AssetEntries"].as_array().into_iter().flatten() {
            if let (Some(id), Some(n)) = (a["PathID"].as_i64(), a["Name"].as_str()) {
                by_pid.entry(id).or_insert_with(|| n.to_string());
            }
        }
    }
    if !any_map {
        return Err("The game file reader wrote no asset map.".into());
    }
    // materials by name (the prefab's folder first)
    let mut mats: HashMap<String, HashMap<String, i64>> = HashMap::new();
    for i in 0..inputs.len() {
        for (p, _) in exported(&o(&format!("mat{i}")), "Material") {
            if let Ok((m, _, tex)) = std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| crate::material::read_material_json(&b)) {
                mats.entry(m.name).or_insert(tex);
            }
        }
    }
    // renderers no prefab names (outfit parts, older copies): the material list their SkinnedMeshRenderers carry,
    // matched by GameObject name (the mesh is assigned at runtime); and which renderers drive blendshapes
    let mut votes: HashMap<String, Vec<(Vec<String>, u32)>> = HashMap::new();
    let mut weighted: BTreeSet<String> = BTreeSet::new();
    for i in 0..inputs.len() {
        for (_, r) in exported(&o(&format!("smr{i}")), "SkinnedMeshRenderer") {
            let g = r["m_GameObject"]["Name"].as_str().unwrap_or("");
            if !assets.contains_key(g) {
                continue;
            }
            let list: Option<Vec<String>> = r["m_Materials"].as_array().map(|a| a.iter().map(|x| x["m_PathID"].as_i64().and_then(|id| by_pid.get(&id).cloned())).collect::<Option<Vec<_>>>()).unwrap_or(None);
            if let Some(l) = list.filter(|l| !l.is_empty()) {
                let v = votes.entry(g.to_string()).or_default();
                match v.iter_mut().find(|x| x.0 == l) {
                    Some(x) => x.1 += 1,
                    None => v.push((l, 1)),
                }
            }
            if r["m_BlendShapeWeights"].as_array().is_some_and(|w| !w.is_empty()) {
                weighted.insert(g.to_string());
            }
        }
    }
    let mut mat_for: HashMap<String, Vec<String>> = votes.iter().map(|(g, c)| (g.clone(), pick_materials(c, &mats))).collect();
    for (g, l) in &prefab_mats {
        mat_for.insert(g.clone(), l.clone());
    }
    // renderers with no SkinnedMeshRenderer in the agent's files (weapons): the game's MAT_<renderer>
    for r in assets.keys() {
        if !mat_for.contains_key(r) && mats.contains_key(&format!("MAT_{r}")) {
            mat_for.insert(r.clone(), vec![format!("MAT_{r}")]);
        }
    }
    let mut headers: HashMap<String, (u32, u32, i32, u32, bool)> = HashMap::new();
    for i in 0..inputs.len() {
        for f in std::fs::read_dir(o(&format!("texraw{i}")).join("Texture2D")).into_iter().flatten().flatten() {
            let p = f.path();
            if let (Some(stem), Ok(raw)) = (p.file_stem().and_then(|s| s.to_str()), std::fs::read(&p))
                && !headers.contains_key(stem)
                && let Some(h) = tex_header(&raw)
            {
                headers.insert(stem.to_string(), h);
            }
        }
    }

    copies.sort_by(|a, b| (&a.r, &a.b, &a.a).cmp(&(&b.r, &b.b, &b.a)));
    let bin = dir.join("bin");
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
    let mut table = Table { version: TABLE_VERSION, agent: agent.to_string(), comps: Vec::new(), draws: Vec::new(), textures: BTreeMap::new(), skipped: notes, extras: 0 };
    let mut seen: HashMap<(String, Vec<String>), usize> = HashMap::new();
    // texture -> drawn by a comp that is not optional
    let mut need_tex: BTreeMap<String, bool> = BTreeMap::new();
    let mut unresolved: BTreeSet<String> = BTreeSet::new();
    for cr in &copies {
        let (rend, asset) = (&cr.r, &cr.a);
        let cname = format!("{rend}@{}", cr.b);
        let info = CopyInfo { blk: cr.b.clone(), rig: cr.rig, lod_group: cr.lod, optional: cr.opt, prefab: cr.prefab };
        let vdir = work.join("var").join(&cr.b);
        let (Ok(raw), Some(mj)) = (std::fs::read(vdir.join("raw").join("Mesh").join(format!("{asset}.dat"))), read_json(&vdir.join("json").join("Mesh").join(format!("{asset}.json")))) else {
            table.skipped.push((cname, "not exported (streamed or unreadable)".into()));
            continue;
        };
        let vc = mj["m_VertexCount"].as_u64().or_else(|| mj["m_VertexCount"].as_str().and_then(|s| s.parse().ok())).unwrap_or(0) as u32;
        let vd = match parse_vertex_data(&raw, vc) {
            Ok(v) => v,
            Err(err) => {
                table.skipped.push((cname, format!("static copy: vertex data not parsed ({err}; packed normals or streamed data)")));
                continue;
            }
        };
        let ch = vd.channels;
        let shapes = shapes_of(&mj);
        let dynamic = shapes.is_some() && weighted.contains(rend);
        let (pstride, pos) = vd.streams.get(&ch[0][0]).cloned().unwrap_or_default();
        if pstride != 40 {
            table.skipped.push((cname, format!("static copy: interleaved position stream stride {pstride}, no bones")));
            continue;
        }
        let Some(tex_sid) = ch[3..12].iter().find(|c| c[3] > 0).map(|c| c[0]) else {
            table.skipped.push((cname, "no texcoord stream".into()));
            continue;
        };
        let blend_sid = if ch[12][3] > 0 { Some(ch[12][0]) } else if ch[13][3] > 0 { Some(ch[13][0]) } else { None };
        let (mut tstride, mut tbytes) = vd.streams[&tex_sid].clone();
        let names = ["COLOR", "TEXCOORD0", "TEXCOORD1", "TEXCOORD2", "TEXCOORD3", "TEXCOORD4", "TEXCOORD5", "TEXCOORD6", "TEXCOORD7"];
        let mut layout: Vec<Channel> = names.iter().zip(&ch[3..12]).filter(|(_, c)| c[3] > 0).map(|(n, c)| (n.to_string(), c[1] as u32, vfmt(c[2]).unwrap().0.to_string(), c[3] as u32)).collect();
        if dynamic {
            // blendshape meshes: the game rebuilds the texcoord VB with every channel as float32 (capture: Belle face)
            let mut out = Vec::with_capacity(vc as usize * 64);
            let mut new_layout = Vec::new();
            let mut off = 0u32;
            for (n, c) in names.iter().zip(&ch[3..12]).filter(|(_, c)| c[3] > 0) {
                new_layout.push((n.to_string(), off, "f32".to_string(), c[3] as u32));
                off += 4 * c[3] as u32;
            }
            for v in 0..vc as usize {
                let row = &tbytes[v * tstride as usize..(v + 1) * tstride as usize];
                for c in ch[3..12].iter().filter(|c| c[3] > 0) {
                    let (f, sz) = vfmt(c[2]).unwrap();
                    for k in 0..c[3] as usize {
                        let o = c[1] as usize + k * sz as usize;
                        let x = match f {
                            "f32" => f32::from_le_bytes(row[o..o + 4].try_into().unwrap()),
                            "f16" => half_to_f32(u16::from_le_bytes(row[o..o + 2].try_into().unwrap())),
                            "unorm8" => row[o] as f32 / 255.0,
                            "unorm16" => u16::from_le_bytes(row[o..o + 2].try_into().unwrap()) as f32 / 65535.0,
                            other => return Err(format!("{asset}: cannot widen {other} texcoords")),
                        };
                        out.extend_from_slice(&x.to_le_bytes());
                    }
                }
            }
            tbytes = out;
            tstride = off;
            layout = new_layout;
        }
        let (bstride, blend) = match blend_sid {
            Some(s) => (vd.streams[&s].0, Some(vd.streams[&s].1.clone())),
            None => (32, None),
        };
        // the blend channels as stored (those in the blend stream)
        let blend_layout: Vec<Channel> = [("BLENDWEIGHT", ch[12]), ("BLENDINDICES", ch[13])]
            .iter()
            .filter(|(_, c)| c[3] > 0 && Some(c[0]) == blend_sid)
            .map(|(n, c)| (n.to_string(), c[1] as u32, vfmt(c[2]).unwrap().0.to_string(), c[3] as u32))
            .collect();
        let bones = bones_of(&mj);
        let idx: Vec<u32> = mj["m_Indices"].as_array().map(|a| a.iter().filter_map(|x| x.as_u64()).map(|x| x as u32).collect()).unwrap_or_default();
        let subs: Vec<(u32, u32)> = mj["m_SubMeshes"].as_array().map(|a| a.iter().map(|s| (s["firstByte"].as_u64().unwrap_or(0) as u32, s["indexCount"].as_u64().unwrap_or(0) as u32)).collect()).unwrap_or_default();
        let b32 = vc > 65535 || subs.iter().any(|s| s.0 % 2 == 1) || (subs.len() > 1 && subs[1].0 == 4 * subs[0].1);
        let ib: Vec<u8> = if b32 { idx.iter().flat_map(|i| i.to_le_bytes()).collect() } else { idx.iter().flat_map(|i| (*i as u16).to_le_bytes()).collect() };
        let esz = if b32 { 4 } else { 2 };
        let shape_data = shapes.filter(|_| dynamic);
        let hash = Hashes {
            ib: buffer_hash(Some(&ib), ib.len() as u32, 0, 2, 0),
            position_vb: if dynamic { buffer_hash(None, pos.len() as u32, 2, 1, 0x10000) } else { buffer_hash(Some(&pos), pos.len() as u32, 0, 0x89, 0) },
            texcoord_vb: buffer_hash(Some(&tbytes), tbytes.len() as u32, 0, 1, 0),
            blend_vb: blend.as_ref().map(|b| buffer_hash(Some(b), b.len() as u32, 0, 1, 0)),
            draw_vb: buffer_hash(None, vc * 40, 0, 0x19, 0),
            // the blendshape pass (S4): deltas DEFAULT SRV|UAV structured, stride 40, with data; base positions as a
            // static mesh's position buffer
            shape_deltas: shape_data.as_ref().map(|(d, ..)| buffer_hash_ex(Some(d), d.len() as u32, 0, 0x88, 0, 0x40, 40)),
            shape_base: shape_data.as_ref().map(|_| buffer_hash(Some(&pos), pos.len() as u32, 0, 0x89, 0)),
            // DYNAMIC, SRV, CPU write, no data, 48 bytes per bone
            bones: Some(buffer_hash(None, 48 * bones.len() as u32, 2, 8, 0x10000)),
        };
        // the same buffers in another block: one comp, all its blocks
        let key = (rend.clone(), hash.all().map(String::from).collect::<Vec<_>>());
        if let Some(&i) = seen.get(&key) {
            table.comps[i].copies.push(info);
            continue;
        }
        seen.insert(key, table.comps.len());
        let blend_bytes = blend.unwrap_or_else(|| vec![0u8; vc as usize * 32]);
        let bone_bytes: Vec<u8> = bones.iter().flat_map(|(h, m)| h.to_le_bytes().into_iter().chain(m.iter().flat_map(|x| x.to_le_bytes()))).collect();
        let mut files: Vec<(&str, &[u8])> = vec![("pos", &pos), ("tex", &tbytes), ("blend", &blend_bytes), ("ib", &ib), ("bones", &bone_bytes)];
        if let Some((d, ..)) = &shape_data {
            files.push(("shapes", d));
        }
        for (k, data) in files {
            let p = Table::bin(dir, &cname, k);
            std::fs::write(&p, data).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        let (shape_frames, shape_channels, shape_full) = shape_data.map(|(_, f, c, w)| (f, c, w)).unwrap_or_default();
        table.comps.push(Comp {
            name: cname.clone(), group: rend.clone(), asset: asset.clone(), vertices: vc, dynamic, tex_stride: tstride, blend_stride: bstride, layout, ib32: b32, hash, copies: vec![info],
            default: false, optional: false, bones: bones.len() as u32, blend_layout, shape_frames, shape_channels, shape_full,
        });
        let mlist = mat_for.get(rend).cloned().unwrap_or_default();
        for (si, (first_byte, count)) in subs.iter().enumerate() {
            let mname = mlist.get(si).or(mlist.last()).cloned();
            let mut slots = BTreeMap::new();
            let mut family = None;
            if let Some(te) = mname.as_ref().and_then(|m| mats.get(m)) {
                family = if te.contains_key("_OtherDataTex") {
                    Some("standard")
                } else if te.contains_key("_MainTex") {
                    Some("face")
                } else {
                    None
                };
                let table_slots: &[(&str, u32)] = match family {
                    Some("standard") => &STANDARD_SLOTS,
                    Some("face") => &FACE_SLOTS,
                    _ => &[],
                };
                for (prop, slot) in table_slots {
                    let Some(id) = te.get(*prop) else { continue };
                    match by_pid.get(id) {
                        Some(name) if headers.contains_key(name) => {
                            slots.insert(*slot, name.clone());
                            *need_tex.entry(name.clone()).or_insert(false) |= !cr.opt;
                        }
                        // a texture the game files read could not give: the draw keeps its colour (a neutral texture
                        // in that slot), so the part still draws
                        other => {
                            unresolved.insert(format!("{} {prop} = {}", mname.as_deref().unwrap_or("?"), other.cloned().unwrap_or_else(|| format!("PathID {id}"))));
                        }
                    }
                }
                // a material with no colour map at all (skill-only effect meshes such as Robin's weapon wings): drawn
                // like a helper mesh, so XXMI still sees the draw
                if family.is_some() && !te.contains_key("_MainTex") {
                    family = None;
                }
            }
            table.draws.push(Draw { comp: cname.clone(), sub: si as u32, first: first_byte / esz, count: *count, material: mname, family: family.map(String::from), slots, vs: None, ps: None, shader_exact: false });
        }
    }
    for u in unresolved {
        table.skipped.push(("texture".into(), format!("not found in the game files: {u}")));
    }
    // the default copy of each renderer, and which renderers are optional
    let lod_blocks: BTreeSet<String> = table.comps.iter().flat_map(|c| c.copies.iter().filter(|i| i.lod_group).map(|i| i.blk.clone())).collect();
    let groups: BTreeSet<String> = table.comps.iter().map(|c| c.group.clone()).collect();
    for g in groups {
        let idx: Vec<usize> = (0..table.comps.len()).filter(|&i| table.comps[i].group == g).collect();
        let cs: Vec<&Comp> = idx.iter().map(|&i| &table.comps[i]).collect();
        let best = idx[choose_default(&cs, &lod_blocks)];
        for &i in &idx {
            table.comps[i].default = i == best;
            table.comps[i].optional = table.comps[i].copies.iter().all(|c| c.optional);
        }
    }
    let t_mesh = t0.elapsed().as_secs_f32() - t_read;
    // every texture's desc; the pictures of those drawn without a mod (an optional renderer's: when a mod hooks it)
    for n in need_tex.keys() {
        let (w, h, uf, mips, srgb) = headers[n];
        let Some((lin, s)) = dxgi_of(uf) else {
            table.skipped.push((n.clone(), format!("texture format {uf} unknown")));
            continue;
        };
        table.textures.insert(n.clone(), Tex { width: w, height: h, mips, unity_format: uf, srgb, dxgi: if srgb { s } else { lin }, png: None, raw: None, hash: None, hash_half: None, empty: false });
    }
    // a draw slot whose texture's format is unknown is left empty
    for d in &mut table.draws {
        d.slots.retain(|_, n| table.textures.contains_key(n));
    }
    let now: Vec<String> = need_tex.iter().filter(|(n, base)| **base && table.textures.contains_key(*n)).map(|(n, _)| n.clone()).collect();
    if !now.is_empty() {
        step(&format!("Reading {agent}'s textures from the game (once)"));
    }
    // the pictures, and beside them the game's texels and shaders (see gamefiles)
    let snapshot = table.clone();
    let extras = std::thread::scope(|s| {
        let h = s.spawn(|| super::gamefiles::compute(&snapshot, dir, &inputs, &work, &blocks));
        let r = if now.is_empty() { Ok(()) } else { read_pictures(&exe, &inputs, &work, dir, &mut table, &now) };
        (r, h.join().unwrap_or(Err("stopped".into())))
    });
    extras.0?;
    match extras.1 {
        Ok(x) => x.apply(&mut table),
        Err(e) => super::note(&format!("{agent}: the game's textures and shaders were not read: {e}")),
    }
    let t_tex = t0.elapsed().as_secs_f32() - t_read - t_mesh;
    std::fs::write(dir.join("table.json"), serde_json::to_vec_pretty(&table).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _ = std::fs::write(dir.join("timing.txt"), format!("read {t_read:.2}s meshes {t_mesh:.2}s textures {t_tex:.2}s\n"));
    let _ = std::fs::remove_dir_all(&work);
    Ok(())
}

/// Reads the pictures of textures `names` (staged in `inputs`, the first that has one wins) into `dir/tex`, noting
/// each in `table`.
fn read_pictures(exe: &Path, inputs: &[PathBuf], work: &Path, dir: &Path, table: &mut Table, names: &[String]) -> Result<(), String> {
    let tex_dir = dir.join("tex");
    let _ = std::fs::create_dir_all(&tex_dir);
    let mut pngs: Vec<PathBuf> = Vec::new();
    for (i, inp) in inputs.iter().enumerate() {
        if empty_dir(inp) {
            continue;
        }
        let png = work.join(format!("texpng{i}"));
        extract::run_args(exe, inp, &png, &["--types", "Texture2D", "--names", &alt(names)])?;
        pngs.extend(extract::files_with(&png, "png"));
    }
    for n in names {
        let found = pngs.iter().find(|p| p.file_stem().and_then(|s| s.to_str()) == Some(n.as_str()));
        let rel = found.and_then(|p| {
            let to = tex_dir.join(format!("{}.png", file_safe(n)));
            std::fs::copy(p, &to).ok().map(|_| format!("tex/{}.png", file_safe(n)))
        });
        if let Some(t) = table.textures.get_mut(n) {
            t.png = rel;
        }
    }
    for i in 0..inputs.len() {
        let _ = std::fs::remove_dir_all(work.join(format!("texpng{i}")));
    }
    Ok(())
}

/// Reads (once) the pictures the table does not have yet for textures `names` (an optional renderer a mod hooks).
pub fn ensure_textures(agent: &str, dir: &Path, names: &[String], step: &dyn Fn(&str)) -> Result<(), String> {
    let Some(mut table) = Table::load(dir) else { return Err("draw table unreadable".into()) };
    let want: Vec<String> = names.iter().filter(|n| table.textures.get(*n).is_some_and(|t| t.png.is_none())).cloned().collect();
    if want.is_empty() {
        return Ok(());
    }
    let e: &Entry = extract::entry(agent).ok_or("unknown agent")?;
    let blocks = extract::game_blocks().ok_or("Zenless Zone Zero is not installed where Huss can find it.")?;
    let exe = extract::tool(step)?;
    step(&format!("Reading {agent}'s outfit textures from the game (once)"));
    let work = replay_dir().join("work").join(format!("{agent}-tex"));
    let _ = std::fs::remove_dir_all(&work);
    // where the prefab index puts each texture first, then the rig lists' texture and material files
    let pf: HashMap<&str, &str> = prefab::entry(agent).map(|p| p.textures.values().map(|(n, b)| (n.as_str(), b.as_str())).collect()).unwrap_or_default();
    let mut first: BTreeSet<&str> = want.iter().filter_map(|n| pf.get(n.as_str()).copied()).collect();
    first.retain(|f| prefab::has_block(&blocks, f));
    let mut rest: BTreeSet<&str> = e.textures.values().map(|(_, b)| b.as_str()).collect();
    rest.extend(e.material_files.iter().map(|s| s.as_str()));
    rest.retain(|f| prefab::has_block(&blocks, f) && !first.contains(f));
    let inputs = [work.join("in"), work.join("in_rig")];
    prefab::stage(&blocks, &first, &inputs[0])?;
    prefab::stage(&blocks, &rest, &inputs[1])?;
    let r = read_pictures(&exe, &inputs, &work, dir, &mut table, &want);
    let _ = std::fs::remove_dir_all(&work);
    r?;
    std::fs::write(dir.join("table.json"), serde_json::to_vec_pretty(&table).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_hashes_match_xxmi() {
        // Jane's skinned output buffer (S1): DEFAULT, VB|SRV|SO, no data, 11002 vertices
        assert_eq!(buffer_hash(None, 11002 * 40, 0, 0x19, 0), "0e1c6740");
        assert_eq!(crc32c(0, b"123456789"), 0xE306_9283);
    }

    #[test]
    fn skin_and_shape_buffer_hashes_match_capture() {
        // bone palettes (3 float4 rows a bone): DYNAMIC, SRV, CPU write — Belle face 6, body 130, and three others
        for (n, h) in [(6, "d3a6d929"), (130, "5f108c9b"), (1, "23de2d6a"), (35, "2e89fd10"), (178, "47a6a389")] {
            assert_eq!(buffer_hash(None, 48 * n, 2, 8, 0x10000), h);
        }
        // the blendshape pass's 16-byte constants: DYNAMIC CB, CPU write
        assert_eq!(buffer_hash(None, 16, 2, 4, 0x10000), "6285d0a1");
        // Belle's face (2776 vertices): the work buffer (DEFAULT SRV|UAV structured, stride 40, no data) and the
        // skin pass's input (DYNAMIC VB, CPU write, no data)
        assert_eq!(buffer_hash_ex(None, 2776 * 40, 0, 0x88, 0, 0x40, 40), "6ad11253");
        assert_eq!(buffer_hash(None, 2776 * 40, 2, 1, 0x10000), "3eb95df2");
    }

    #[test]
    fn halves() {
        assert_eq!(half_to_f32(0x3c00), 1.0);
        assert_eq!(half_to_f32(0xc000), -2.0);
        assert_eq!(half_to_f32(0x0001), 5.960_464_5e-8);
    }
}
