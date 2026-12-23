//! The game's own texel bytes and shader bytecode for the replay, read from the user's game files with the same
//! reader as the rest of the table (AnimeStudio), so XXMI sees the game's textures and shaders as in game: texture-hash
//! overrides (`[TextureOverride] hash = <texture>`), `[ShaderOverride]`, ShaderRegex patches (ZZMI's texture override
//! enabler, RabbitFX), TTLib's `ps ==` filters. Rules from spike S3 (research/S3-textures-shaders.md).
//!
//! Textures: a Texture2D's texels are its `m_StreamData` slice of the bundle's .resS, all mips, mip 0 first, tightly
//! packed. AnimeStudio writes exactly that slice when its texture conversion is off, so a copy of the reader with
//! `convertTexture` off (hard links, one changed setting) dumps them. The game creates the texture DEFAULT / SRV with
//! every mip and that data, in the DXGI format of its Unity format (sRGB when the texture is), so XXMI's hash is
//! crc32c(crc32c(mip 0, first W*H bytes), the desc). Exceptions:
//! - RGB24 (normal maps) has no D3D11 format: the game creates it empty as RGBA8 and fills it afterwards, so its hash
//!   is the desc alone (every 1024x1024 11-mip normal map is ebac056e). No texels are kept for it.
//! - Crunched DXT1/DXT5 is unpacked to BC1/BC3 (level 0, by the reader's own crunch library).
//! - The game's "half" texture quality drops mip 0: desc W/2, H/2, mips - 1, data from mip 1. Both hashes are kept; the
//!   replay uses half for a texture only when a mod names its half hash and not its full one.
//!
//! Shaders: a Unity Shader holds LZ4-compressed segments per platform; each holds DXBC programs. 3DMigoto's hash is
//! FNV-1 64 (zero basis) over the whole DXBC. Which program a material draws with depends on runtime keywords too, so
//! `zzz_shaders.json` maps (shader, material keywords) to the colour pass VS/PS hashes, learned once from a capture;
//! a keyword set it does not know uses its shader's base variant. The bytecode is cached once per game version in
//! `<replay>\shaders`, never shipped.

use super::table::{Table, crc32c, replay_dir};
use crate::extract;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Bumped when what `compute` adds changes: tables with an older one get it added again.
pub const EXTRAS_VERSION: u32 = 1;

const SHADERS: &str = include_str!("../zzz_shaders.json");

#[derive(Deserialize)]
struct ShaderIndex {
    shaders: HashMap<String, ShaderRef>,
    variants: HashMap<String, (String, String)>,
}

#[derive(Deserialize)]
struct ShaderRef {
    name: String,
    blk: String,
}

fn shader_index() -> &'static ShaderIndex {
    static I: std::sync::OnceLock<ShaderIndex> = std::sync::OnceLock::new();
    I.get_or_init(|| serde_json::from_str(SHADERS).expect("zzz_shaders.json"))
}

/// Where the game's shader bytecode is cached, one file per 3DMigoto hash.
pub fn shader_file(hash: &str) -> PathBuf {
    replay_dir().join("shaders").join(format!("{hash}.dxbc"))
}

// ------------------------------------------------------------------ texture hash

/// Unity TextureFormat -> (bytes per block or pixel, block size) of its texels as stored. Crunched formats: of what
/// they unpack to.
pub fn unity_block(ufmt: i32) -> Option<(u32, u32)> {
    Some(match ufmt {
        25 | 24 | 12 | 27 | 29 => (16, 4),
        10 | 26 | 28 => (8, 4),
        3 => (3, 1),
        4 | 5 => (4, 1),
        17 => (8, 1),
        20 => (16, 1),
        1 | 63 => (1, 1),
        _ => return None,
    })
}

/// Bytes of each mip as stored.
pub fn mip_sizes(ufmt: i32, w: u32, h: u32, mips: u32) -> Option<Vec<usize>> {
    let (bpb, blk) = unity_block(ufmt)?;
    Some(
        (0..mips.max(1))
            .map(|m| {
                let (mw, mh) = ((w >> m).max(1), (h >> m).max(1));
                if blk == 4 { (mw.div_ceil(4) * mh.div_ceil(4) * bpb) as usize } else { (mw * mh * bpb) as usize }
            })
            .collect(),
    )
}

/// D3D11_TEXTURE2D_DESC as the game creates its textures (DEFAULT, SHADER_RESOURCE), as 11 little-endian u32.
fn desc_bytes(w: u32, h: u32, mips: u32, dxgi: u32) -> Vec<u8> {
    [w, h, mips, 1, dxgi, 1, 0, 0, 8, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// The hash XXMI gives a texture (texture_hash = 0): crc32c of mip 0's first W*H bytes (all of it when shorter; none:
/// 0), then of the desc.
pub fn tex_hash(mip0: Option<&[u8]>, w: u32, h: u32, mips: u32, dxgi: u32) -> String {
    let seed = mip0.map_or(0, |m| crc32c(0, &m[..m.len().min((w * h) as usize)]));
    format!("{:08x}", crc32c(seed, &desc_bytes(w, h, mips, dxgi)))
}

// ------------------------------------------------------------------ shaders

/// 3DMigoto's shader hash: FNV-1 64 with a zero basis.
pub fn fnv1_64(d: &[u8]) -> u64 {
    let mut h: u64 = 0;
    for &b in d {
        h = h.wrapping_mul(0x100000001b3) ^ b as u64;
    }
    h
}

/// LZ4 block decompression.
pub fn lz4_block(src: &[u8], out_len: usize) -> Result<Vec<u8>, String> {
    let bad = || "LZ4 data cut short".to_string();
    let mut out: Vec<u8> = Vec::with_capacity(out_len);
    let mut i = 0usize;
    let more = |i: &mut usize, mut n: usize| -> Result<usize, String> {
        loop {
            let b = *src.get(*i).ok_or_else(bad)?;
            *i += 1;
            n += b as usize;
            if b != 255 {
                return Ok(n);
            }
        }
    };
    while i < src.len() {
        let tok = src[i];
        i += 1;
        let mut lit = (tok >> 4) as usize;
        if lit == 15 {
            lit = more(&mut i, lit)?;
        }
        out.extend_from_slice(src.get(i..i + lit).ok_or_else(bad)?);
        i += lit;
        if i >= src.len() {
            break;
        }
        let off = u16::from_le_bytes(src.get(i..i + 2).ok_or_else(bad)?.try_into().unwrap()) as usize;
        i += 2;
        let mut ml = (tok & 15) as usize;
        if ml == 15 {
            ml = more(&mut i, ml)?;
        }
        ml += 4;
        if off == 0 || off > out.len() {
            return Err("LZ4 match before the start".into());
        }
        let start = out.len() - off;
        for k in 0..ml {
            let b = out[start + k];
            out.push(b);
        }
    }
    if out.len() != out_len {
        return Err(format!("LZ4: {} bytes, {out_len} expected", out.len()));
    }
    Ok(out)
}

/// The compiled programs of a raw Unity Shader object, by 3DMigoto hash: finds `platforms`, `offsets`,
/// `compressedLengths`, `decompressedLengths` and `compressedBlob` (u32-counted arrays, the three per-platform lists
/// of the same lengths, every segment inside the blob), decompresses the D3D11 segments and takes each DXBC in them.
pub fn shader_programs(raw: &[u8], wanted: &HashSet<u64>) -> HashMap<u64, Vec<u8>> {
    let n = raw.len();
    let u = |o: usize| -> Option<u32> { raw.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())) };
    let lists_at = |p: usize| -> Option<(Vec<u32>, Vec<[Vec<u32>; 3]>, usize, usize)> {
        let c = u(p)? as usize;
        if !(1..=8).contains(&c) {
            return None;
        }
        let plats: Vec<u32> = (0..c).map(|i| u(p + 4 + 4 * i)).collect::<Option<_>>()?;
        if plats.iter().any(|&x| x > 40) {
            return None;
        }
        let mut o = p + 4 + 4 * c;
        let mut lists: Vec<Vec<Vec<u32>>> = Vec::new();
        for _ in 0..3 {
            if u(o)? as usize != c {
                return None;
            }
            o += 4;
            let mut l = Vec::new();
            for _ in 0..c {
                let k = u(o)? as usize;
                o += 4;
                if k == 0 || k > 100_000 || o + 4 * k > n {
                    return None;
                }
                l.push((0..k).map(|j| u(o + 4 * j)).collect::<Option<Vec<u32>>>()?);
                o += 4 * k;
            }
            lists.push(l);
        }
        let blob_len = u(o)? as usize;
        o += 4;
        if o + blob_len > n {
            return None;
        }
        let mut per = Vec::new();
        for i in 0..c {
            let (a, b, d) = (&lists[0][i], &lists[1][i], &lists[2][i]);
            if a.len() != b.len() || b.len() != d.len() || a.iter().zip(b).any(|(x, y)| *x as usize + *y as usize > blob_len) {
                return None;
            }
            per.push([a.clone(), b.clone(), d.clone()]);
        }
        Some((plats, per, o, blob_len))
    };
    let mut out = HashMap::new();
    let mut p = 0;
    while p + 64 < n {
        if let Some((plats, per, blob, blob_len)) = lists_at(p) {
            let blob = &raw[blob..blob + blob_len];
            // ShaderCompilerPlatform D3D11 = 4
            for (i, _) in plats.iter().enumerate().filter(|(_, x)| **x == 4) {
                let [offs, clen, dlen] = &per[i];
                for k in 0..offs.len() {
                    let Ok(seg) = lz4_block(&blob[offs[k] as usize..offs[k] as usize + clen[k] as usize], dlen[k] as usize) else { continue };
                    let mut j = 0;
                    while j + 32 <= seg.len() {
                        if &seg[j..j + 4] == b"DXBC" {
                            let size = u32::from_le_bytes(seg[j + 24..j + 28].try_into().unwrap()) as usize;
                            if size > 32 && j + size <= seg.len() {
                                let h = fnv1_64(&seg[j..j + size]);
                                if wanted.contains(&h) {
                                    out.entry(h).or_insert_with(|| seg[j..j + size].to_vec());
                                }
                                j += size;
                                continue;
                            }
                        }
                        j += 1;
                    }
                }
            }
            return out;
        }
        p += 4;
    }
    out
}

/// A raw Unity Material: its name, its shader's PathID and its keywords (`m_Name` length-prefixed and 4-aligned,
/// `m_Shader` as i32 FileID + i64 PathID, then the `m_ShaderKeywords` string).
pub fn material_raw(raw: &[u8]) -> Option<(String, i64, Vec<String>)> {
    let u = |o: usize| raw.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let n = u(0)?;
    let name = String::from_utf8_lossy(raw.get(4..4 + n)?).into_owned();
    let o = (4 + n + 3) & !3;
    let pid = i64::from_le_bytes(raw.get(o + 4..o + 12)?.try_into().ok()?);
    let k = u(o + 12)?;
    let kw = if k < 4096 { raw.get(o + 16..o + 16 + k).map(|b| String::from_utf8_lossy(b).split_whitespace().map(String::from).collect()).unwrap_or_default() } else { Vec::new() };
    Some((name, pid, kw))
}

// ------------------------------------------------------------------ crunch

/// Unpacks level 0 of a crunched texture to its DXT blocks, with the reader's own crunch library
/// (Texture2DDecoderNative, beside AnimeStudio): Unity's crunch first, then the original.
#[cfg(windows)]
fn unpack_crunch(data: &[u8], reader_dir: &Path) -> Result<Vec<u8>, String> {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(m: *mut c_void, name: *const u8) -> *mut c_void;
    }
    type Unpack = unsafe extern "C" fn(*const u8, u32, *mut *mut c_void, *mut u32) -> u8;
    type Dispose = unsafe extern "C" fn(*mut *mut c_void);
    let dll = extract::files_with(reader_dir, "dll").into_iter().find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Texture2DDecoderNative.dll"))).ok_or("no crunch library beside the game file reader")?;
    let w: Vec<u16> = dll.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
    // SAFETY: a plain C library from the reader's own folder; its functions take a buffer and return one it owns
    unsafe {
        let m = LoadLibraryW(w.as_ptr());
        if m.is_null() {
            return Err(format!("{}: not loadable", dll.display()));
        }
        let dispose = GetProcAddress(m, c"DisposeBuffer".as_ptr() as *const u8);
        if dispose.is_null() {
            return Err("crunch library without DisposeBuffer".into());
        }
        let dispose: Dispose = std::mem::transmute(dispose);
        for f in [c"UnpackUnityCrunch", c"UnpackCrunch"] {
            let p = GetProcAddress(m, f.as_ptr() as *const u8);
            if p.is_null() {
                continue;
            }
            let unpack: Unpack = std::mem::transmute(p);
            let mut out: *mut c_void = std::ptr::null_mut();
            let mut len = 0u32;
            if unpack(data.as_ptr(), data.len() as u32, &mut out, &mut len) != 0 && !out.is_null() {
                let v = std::slice::from_raw_parts(out as *const u8, len as usize).to_vec();
                dispose(&mut out);
                return Ok(v);
            }
        }
    }
    Err("crunch unpack failed".into())
}

#[cfg(not(windows))]
fn unpack_crunch(_: &[u8], _: &Path) -> Result<Vec<u8>, String> {
    Err("crunch unpack needs Windows".into())
}

// ------------------------------------------------------------------ the texel reader

/// A copy of the game file reader that writes textures as stored (texture conversion off): hard links to its files,
/// its settings file changed. Made once next to it.
pub fn texel_tool(step: &dyn Fn(&str)) -> Result<PathBuf, String> {
    let exe = extract::tool(step)?;
    let src = exe.parent().ok_or("reader folder")?.to_path_buf();
    let dst = crate::library::cache_dir().join("tools").join("AnimeStudio-texels");
    let stamp = format!("{:?}", std::fs::metadata(&exe).and_then(|m| m.modified()).ok());
    let mark = dst.join(".huss-texels");
    let rel = exe.strip_prefix(&src).map_err(|e| e.to_string())?.to_path_buf();
    if std::fs::read_to_string(&mark).is_ok_and(|s| s == stamp) && dst.join(&rel).is_file() {
        return Ok(dst.join(rel));
    }
    let _ = std::fs::remove_dir_all(&dst);
    let mut stack = vec![src.clone()];
    let mut configs = 0;
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?.flatten() {
            let p = e.path();
            let to = dst.join(p.strip_prefix(&src).map_err(|e| e.to_string())?);
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| format!("{}: {e}", to.display()))?;
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.eq_ignore_ascii_case("AnimeStudio.CLI.dll.config") {
                let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                let changed = text.replace("key=\"convertTexture\" value=\"True\"", "key=\"convertTexture\" value=\"False\"");
                if !changed.contains("key=\"convertTexture\" value=\"False\"") {
                    return Err("the game file reader has no texture conversion setting".into());
                }
                std::fs::write(&to, changed).map_err(|e| format!("{}: {e}", to.display()))?;
                configs += 1;
            } else if std::fs::hard_link(&p, &to).is_err() {
                std::fs::copy(&p, &to).map_err(|e| format!("{}: {e}", to.display()))?;
            }
        }
    }
    if configs == 0 {
        return Err("the game file reader has no settings file".into());
    }
    std::fs::write(&mark, stamp).map_err(|e| e.to_string())?;
    Ok(dst.join(rel))
}

// ------------------------------------------------------------------ what a table gets

/// What `compute` found for a table: per texture, per draw.
#[derive(Default)]
pub struct Extras {
    /// texture -> (raw file relative to the table, hash, half hash, created empty)
    pub tex: BTreeMap<String, (Option<String>, String, Option<String>, bool)>,
    /// table draw index -> (vs hash, ps hash, exact variant)
    pub draws: BTreeMap<usize, (String, String, bool)>,
    pub notes: Vec<String>,
}

impl Extras {
    pub fn apply(self, table: &mut Table) {
        for (n, (raw, hash, half, empty)) in self.tex {
            if let Some(t) = table.textures.get_mut(&n) {
                t.raw = raw;
                t.hash = Some(hash);
                t.hash_half = half;
                t.empty = empty;
            }
        }
        for d in table.draws.iter_mut() {
            d.vs = None;
            d.ps = None;
        }
        for (i, (vs, ps, exact)) in self.draws {
            if let Some(d) = table.draws.get_mut(i) {
                d.vs = Some(vs);
                d.ps = Some(ps);
                d.shader_exact = exact;
            }
        }
        table.skipped.retain(|s| !s.1.starts_with("game data: "));
        table.skipped.extend(self.notes.into_iter().map(|n| ("extras".to_string(), format!("game data: {n}"))));
        table.extras = EXTRAS_VERSION;
    }
}

fn file_safe(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '@' | '.') { c } else { '_' }).collect()
}

fn alt(names: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let v: Vec<String> = names.into_iter().map(|n| extract::exact(n.as_ref())).collect();
    format!("^({})$", v.join("|"))
}

/// Reads the game's texels for the table's textures and its materials' shaders, from the game files staged in
/// `inputs` (a texture or material in several: the first folder's) (`work` is scratch space). Writes texel files into
/// `dir/raw` and shader bytecode into the shader cache.
pub fn compute(table: &Table, dir: &Path, inputs: &[PathBuf], work: &Path, blocks: &Path) -> Result<Extras, String> {
    let quiet = |_: &str| {};
    let exe = extract::tool(&quiet)?;
    let texel_exe = texel_tool(&quiet)?;
    let reader_dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut ex = Extras::default();
    let tex_names: Vec<&String> = table.textures.keys().collect();
    let mut mat_names: Vec<&str> = table.draws.iter().filter_map(|d| d.material.as_deref()).collect();
    mat_names.sort();
    mat_names.dedup();
    // the shipped variants' programs missing from the cache, by the Blocks file holding them
    let idx = shader_index();
    let mut want_sh: HashMap<&str, (HashSet<u64>, BTreeMap<&str, ()>)> = HashMap::new();
    for (key, (vs, ps)) in &idx.variants {
        let sname = key.split('|').next().unwrap_or("");
        let Some(sref) = idx.shaders.values().find(|s| s.name == sname) else { continue };
        for h in [vs, ps] {
            if !shader_file(h).is_file()
                && let Ok(v) = u64::from_str_radix(h, 16)
            {
                let e = want_sh.entry(sref.blk.as_str()).or_default();
                e.0.insert(v);
                e.1.insert(sname, ());
            }
        }
    }
    let texels: Vec<PathBuf> = (0..inputs.len()).map(|i| work.join(format!("texels{i}"))).collect();
    let matraw: Vec<PathBuf> = (0..inputs.len()).map(|i| work.join(format!("matraw{i}"))).collect();
    let shin = work.join("shin");
    let shraw = work.join("shraw");
    let filled = |d: &Path| std::fs::read_dir(d).is_ok_and(|mut r| r.next().is_some());
    let r: Vec<Result<(), String>> = std::thread::scope(|s| {
        let a = s.spawn(|| -> Result<(), String> {
            for (inp, out) in inputs.iter().zip(&texels) {
                if !tex_names.is_empty() && filled(inp) {
                    extract::run_args(&texel_exe, inp, out, &["--types", "Texture2D", "--names", &alt(&tex_names)])?;
                }
            }
            Ok(())
        });
        let b = s.spawn(|| -> Result<(), String> {
            for (inp, out) in inputs.iter().zip(&matraw) {
                if !mat_names.is_empty() && filled(inp) {
                    extract::run_args(&exe, inp, out, &["--types", "Material", "--names", &alt(&mat_names), "--export_type", "Raw"])?;
                }
            }
            Ok(())
        });
        let c = s.spawn(|| -> Result<(), String> {
            if want_sh.is_empty() {
                return Ok(());
            }
            let blks: std::collections::BTreeSet<&str> = want_sh.keys().copied().filter(|b| blocks.join(format!("{b}.blk")).is_file()).collect();
            if blks.is_empty() {
                return Err("the game's character shaders are not where this Huss expects them (the game may have updated)".into());
            }
            extract::stage(blocks, &blks, &shin)?;
            let names: Vec<&str> = want_sh.values().flat_map(|v| v.1.keys().copied()).collect();
            extract::run_args(&exe, &shin, &shraw, &["--types", "Shader", "--names", &alt(&names), "--export_type", "Raw"])?;
            let all: HashSet<u64> = want_sh.values().flat_map(|v| v.0.iter().copied()).collect();
            let mut found = 0;
            let sd = replay_dir().join("shaders");
            std::fs::create_dir_all(&sd).map_err(|e| format!("{}: {e}", sd.display()))?;
            for f in extract::files_with(&shraw, "dat") {
                let raw = std::fs::read(&f).map_err(|e| format!("{}: {e}", f.display()))?;
                for (h, bc) in shader_programs(&raw, &all) {
                    let to = shader_file(&format!("{h:016x}"));
                    let tmp = to.with_extension("part");
                    std::fs::write(&tmp, &bc).and_then(|_| std::fs::rename(&tmp, &to)).map_err(|e| format!("{}: {e}", to.display()))?;
                    found += 1;
                }
            }
            let _ = std::fs::remove_dir_all(&shin);
            if found < all.len() {
                return Err(format!("{} of the game's {} character shader programs were not in its files", all.len() - found, all.len()));
            }
            Ok(())
        });
        vec![a.join().unwrap_or(Err("texel read stopped".into())), b.join().unwrap_or(Err("material read stopped".into())), c.join().unwrap_or(Err("shader read stopped".into()))]
    });
    let mut r = r.into_iter();
    let (rt, rm, rs) = (r.next().unwrap(), r.next().unwrap(), r.next().unwrap());
    rt?;
    if let Err(e) = rm {
        ex.notes.push(format!("materials not read raw ({e}): no game shaders"));
    }
    if let Err(e) = rs {
        ex.notes.push(format!("shaders: {e}"));
    }
    // texels: one file per texture, compressed when that saves a fair share
    let mut files: HashMap<String, PathBuf> = HashMap::new();
    for t in &texels {
        for p in extract::files_with(t, "tex") {
            if let Some(n) = p.file_stem().and_then(|s| s.to_str()) {
                files.entry(n.to_string()).or_insert(p);
            }
        }
    }
    let raw_dir = dir.join("raw");
    let _ = std::fs::remove_dir_all(&raw_dir);
    std::fs::create_dir_all(&raw_dir).map_err(|e| format!("{}: {e}", raw_dir.display()))?;
    let jobs: Vec<(&String, &super::table::Tex)> = table.textures.iter().collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: std::sync::Mutex<Vec<(String, Result<(Option<String>, String, Option<String>, bool), String>)>> = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let Some((name, t)) = jobs.get(i) else { break };
                let r = one_texture(name, t, files.get(name.as_str()), &raw_dir, &reader_dir);
                results.lock().unwrap().push((name.to_string(), r));
            });
        }
    });
    for (n, r) in results.into_inner().unwrap() {
        match r {
            Ok(v) => {
                ex.tex.insert(n, v);
            }
            Err(e) => ex.notes.push(format!("{n}: {e}")),
        }
    }
    for t in &texels {
        let _ = std::fs::remove_dir_all(t);
    }
    // each colour draw's game VS/PS: its material's shader and keywords
    let mut mats: HashMap<String, (i64, Vec<String>)> = HashMap::new();
    for m in &matraw {
        for f in extract::files_with(m, "dat") {
            if let Some((name, pid, mut kw)) = std::fs::read(&f).ok().as_deref().and_then(material_raw) {
                kw.sort();
                mats.entry(name).or_insert((pid, kw));
            }
        }
        let _ = std::fs::remove_dir_all(m);
    }
    let _ = std::fs::remove_dir_all(&shraw);
    let mut unknown: BTreeMap<String, u32> = BTreeMap::new();
    for (i, d) in table.draws.iter().enumerate() {
        if d.family.is_none() {
            continue;
        }
        let Some((pid, kw)) = d.material.as_ref().and_then(|m| mats.get(m)) else { continue };
        let Some(sref) = idx.shaders.get(&pid.to_string()) else {
            *unknown.entry(format!("shader {pid}")).or_default() += 1;
            continue;
        };
        let key = format!("{}|{}", sref.name, kw.join(" "));
        let (pair, exact) = match idx.variants.get(&key) {
            Some(p) => (p, true),
            None => match nearest_variant(&sref.name, kw) {
                Some((k, p)) => {
                    *unknown.entry(format!("variant {key} ({k} used)")).or_default() += 1;
                    (p, false)
                }
                None => continue,
            },
        };
        if shader_file(&pair.0).is_file() && shader_file(&pair.1).is_file() {
            ex.draws.insert(i, (pair.0.clone(), pair.1.clone(), exact));
        }
    }
    for (k, n) in unknown {
        ex.notes.push(format!("{k}: {n} draws"));
    }
    Ok(ex)
}

/// For a keyword set the index does not know: the shader's known variant with the most of its keywords and no other.
fn nearest_variant(shader: &str, kw: &[String]) -> Option<(&'static str, &'static (String, String))> {
    shader_index()
        .variants
        .iter()
        .filter_map(|(k, p)| {
            let (s, ks) = k.split_once('|')?;
            let ks: Vec<&str> = ks.split_whitespace().collect();
            (s == shader && ks.iter().all(|x| kw.iter().any(|m| m == x))).then_some((ks.len(), k.as_str(), p))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(a.1)))
        .map(|(_, k, p)| (k, p))
}

/// One texture's texels and hashes: (raw file, hash, half hash, created empty).
fn one_texture(name: &str, t: &super::table::Tex, file: Option<&PathBuf>, raw_dir: &Path, reader_dir: &Path) -> Result<(Option<String>, String, Option<String>, bool), String> {
    let half_desc = (t.mips > 1).then(|| ((t.width >> 1).max(1), (t.height >> 1).max(1), t.mips - 1));
    // RGB24: created empty and filled afterwards, so the desc alone
    if t.unity_format == 3 {
        let half = half_desc.map(|(w, h, m)| tex_hash(None, w, h, m, t.dxgi));
        return Ok((None, tex_hash(None, t.width, t.height, t.mips, t.dxgi), half, true));
    }
    let f = file.ok_or("its texels were not read")?;
    let mut bytes = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
    let sizes = mip_sizes(t.unity_format, t.width, t.height, t.mips).ok_or("format unknown")?;
    if t.unity_format == 28 || t.unity_format == 29 {
        // crunched: level 0 unpacked; the smaller mips are not used for the hash or the model
        let mut l0 = unpack_crunch(&bytes, reader_dir)?;
        l0.resize(sizes[0], 0);
        l0.resize(sizes.iter().sum(), 0);
        bytes = l0;
    }
    let total: usize = sizes.iter().sum();
    if bytes.len() < total {
        return Err(format!("{} texel bytes, {total} expected", bytes.len()));
    }
    bytes.truncate(total);
    let hash = tex_hash(Some(&bytes[..sizes[0]]), t.width, t.height, t.mips, t.dxgi);
    let half = half_desc.map(|(w, h, m)| tex_hash(Some(&bytes[sizes[0]..sizes[0] + sizes[1]]), w, h, m, t.dxgi));
    let packed = {
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(Vec::with_capacity(bytes.len() / 2), flate2::Compression::fast());
        z.write_all(&bytes).map_err(|e| e.to_string())?;
        z.finish().map_err(|e| e.to_string())?
    };
    let (rel, data) = if packed.len() < bytes.len() * 9 / 10 { (format!("raw/{}.z", file_safe(name)), &packed) } else { (format!("raw/{}.bin", file_safe(name)), &bytes) };
    let to = raw_dir.parent().unwrap().join(&rel);
    std::fs::write(&to, data).map_err(|e| format!("{}: {e}", to.display()))?;
    Ok((Some(rel), hash, half, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_map_hash_is_the_desc() {
        // every 1024x1024 11-mip RGB24 normal map, created empty as R8G8B8A8_UNORM (S3)
        assert_eq!(tex_hash(None, 1024, 1024, 11, 28), "ebac056e");
    }

    #[test]
    fn lz4_and_fnv() {
        // "abcabcabcabc": 3 literals, then a 9-byte match at offset 3
        let src = [0x35, b'a', b'b', b'c', 3, 0, 0x00];
        assert!(lz4_block(&src[..6], 12).is_ok_and(|v| v == b"abcabcabcabc"));
        assert_eq!(fnv1_64(b""), 0);
        assert_eq!(fnv1_64(&[1]), 1);
    }

    #[test]
    fn nearest_known_variant() {
        let kw = vec!["_MATCAP_ON".to_string(), "_RENDERTYPE_HAIR".to_string()];
        assert_eq!(nearest_variant("miHoYo/Character/NapAvatarStandard", &kw).map(|v| v.1.1.as_str()), Some("8777c094d247bd94"));
        assert_eq!(nearest_variant("miHoYo/Character/NapAvatarStandard", &["_X".to_string()]).map(|v| v.1.1.as_str()), Some("47780b20cda9e886"));
        assert!(nearest_variant("Other", &kw).is_none());
    }

    #[test]
    fn material_keywords() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&5u32.to_le_bytes());
        raw.extend_from_slice(b"MAT_A\0\0\0");
        raw.extend_from_slice(&5i32.to_le_bytes());
        raw.extend_from_slice(&3888839570379262989i64.to_le_bytes());
        raw.extend_from_slice(&10u32.to_le_bytes());
        raw.extend_from_slice(b"_MATCAP_ON");
        assert_eq!(material_raw(&raw), Some(("MAT_A".into(), 3888839570379262989, vec!["_MATCAP_ON".to_string()])));
    }
}
