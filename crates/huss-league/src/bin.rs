//! League property .bin files (formats/bin.js).

use crate::reader::{err, Reader, Result};
use huss_core::hash::fnv1a;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub enum Value {
    None,
    Bool(bool),
    I(i64),
    U(u64),
    F32(f32),
    Floats(Vec<f32>),
    Rgba([u8; 4]),
    Str(String),
    /// u32 name hash (or u64 in "wide" files).
    Hash(u64),
    /// xxh64 path hash.
    File(u64),
    Link(u32),
    List(Vec<Value>),
    Struct(Box<Struct>),
    Map(Vec<(Value, Value)>),
}

/// Fields of an entry or struct, in file order (like the JS Map: a repeated hash replaces the
/// earlier value but keeps its place).
#[derive(Debug, Clone, Default)]
pub struct Fields(pub Vec<(u32, Value)>);

impl Fields {
    pub fn get(&self, hash: &u32) -> Option<&Value> {
        self.0.iter().find(|(h, _)| h == hash).map(|(_, v)| v)
    }
    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.0.iter().map(|(_, v)| v)
    }
    pub fn iter(&self) -> impl Iterator<Item = &(u32, Value)> {
        self.0.iter()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    fn insert(&mut self, hash: u32, v: Value) {
        match self.0.iter_mut().find(|(h, _)| *h == hash) {
            Some(slot) => slot.1 = v,
            None => self.0.push((hash, v)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Struct {
    pub class_hash: u32,
    pub fields: Fields,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub class_hash: u32,
    pub path_hash: u32,
    pub fields: Fields,
}

#[derive(Debug, Clone, Default)]
pub struct Bin {
    pub version: u32,
    pub linked: Vec<String>,
    pub entries: Vec<Entry>,
}

impl Value {
    pub fn str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_struct(&self) -> Option<&Struct> {
        match self {
            Value::Struct(s) => Some(s),
            _ => None,
        }
    }
    /// A number used as a key/link (hash, link, u32).
    pub fn key(&self) -> Option<u64> {
        match self {
            Value::Hash(h) | Value::File(h) | Value::U(h) => Some(*h),
            Value::Link(l) => Some(*l as u64),
            Value::I(i) => Some(*i as u64),
            _ => None,
        }
    }
}

/// A reference to a file: a path string or an xxh64 path hash.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FileRef {
    Path(String),
    Hash(u64),
}

impl FileRef {
    fn from(v: &Value) -> Option<Self> {
        match v {
            Value::Str(s) if !s.is_empty() => Some(FileRef::Path(s.clone())),
            Value::File(h) | Value::U(h) if *h != 0 => Some(FileRef::Hash(*h)),
            _ => None,
        }
    }
}

const NONE: u8 = 0;
const BOOL: u8 = 1;
const I8: u8 = 2;
const U8: u8 = 3;
const I16: u8 = 4;
const U16: u8 = 5;
const I32: u8 = 6;
const U32: u8 = 7;
const I64: u8 = 8;
const U64: u8 = 9;
const F32: u8 = 10;
const VEC2: u8 = 11;
const VEC3: u8 = 12;
const VEC4: u8 = 13;
const MTX44: u8 = 14;
const RGBA: u8 = 15;
const STRING: u8 = 16;
const HASH: u8 = 17;
const FILE: u8 = 18;
const LIST: u8 = 0x80;
const LIST2: u8 = 0x81;
const POINTER: u8 = 0x82;
const EMBED: u8 = 0x83;
const LINK: u8 = 0x84;
const OPTION: u8 = 0x85;
const MAP: u8 = 0x86;
const FLAG: u8 = 0x87;

pub fn parse(data: &[u8]) -> Result<Bin> {
    let mut r = Reader::new(data);
    let mut magic = r.fixed_str(4)?;
    if magic == "PTCH" {
        r.skip(8);
        magic = r.fixed_str(4)?;
    }
    if magic != "PROP" {
        return err("Not a property .bin file");
    }
    let version = r.u32()?;
    let mut linked = Vec::new();
    if version >= 2 {
        for _ in 0..r.u32()? {
            linked.push(r.str16()?);
        }
    }
    let count = r.u32()? as usize;
    let mut classes = Vec::with_capacity(count);
    for _ in 0..count {
        classes.push(r.u32()?);
    }
    let mut entries = Vec::new();
    for class_hash in classes {
        let length = r.u32()? as usize;
        let start = r.pos;
        let end = start + length;
        // Hash values are 4 bytes in most files but 8 in some (map materials). An entry is read
        // correctly when its fields end exactly where the entry ends, so try both widths.
        for wide in [false, true] {
            r.seek(start);
            let res = (|| -> Result<Entry> {
                let path_hash = r.u32()?;
                let fields = fields(&mut r, wide)?;
                Ok(Entry { class_hash, path_hash, fields })
            })();
            if let Ok(e) = res {
                if r.pos == end {
                    entries.push(e);
                    break;
                }
            }
        }
        if end > data.len() {
            break;
        }
        r.seek(end);
    }
    Ok(Bin { version, linked, entries })
}

fn fields(r: &mut Reader, wide: bool) -> Result<Fields> {
    let n = r.u16()?;
    let mut out = Fields(Vec::with_capacity(n as usize));
    for _ in 0..n {
        let hash = r.u32()?;
        let t = r.u8()?;
        out.insert(hash, value(r, t, wide)?);
    }
    Ok(out)
}

fn value(r: &mut Reader, t: u8, wide: bool) -> Result<Value> {
    Ok(match t {
        NONE => Value::None,
        BOOL | FLAG => Value::Bool(r.u8()? != 0),
        I8 => Value::I(r.i8()? as i64),
        U8 => Value::U(r.u8()? as u64),
        I16 => Value::I(r.i16()? as i64),
        U16 => Value::U(r.u16()? as u64),
        I32 => Value::I(r.i32()? as i64),
        HASH => Value::Hash(if wide { r.u64()? } else { r.u32()? as u64 }),
        U32 => Value::U(r.u32()? as u64),
        LINK => Value::Link(r.u32()?),
        I64 => Value::I(r.i64()?),
        U64 => Value::U(r.u64()?),
        FILE => Value::File(r.u64()?),
        F32 => Value::F32(r.f32()?),
        VEC2 => Value::Floats(r.floats::<2>()?.to_vec()),
        VEC3 => Value::Floats(r.floats::<3>()?.to_vec()),
        VEC4 => Value::Floats(r.floats::<4>()?.to_vec()),
        MTX44 => Value::Floats(r.floats::<16>()?.to_vec()),
        RGBA => Value::Rgba([r.u8()?, r.u8()?, r.u8()?, r.u8()?]),
        STRING => Value::Str(r.str16()?),
        LIST | LIST2 => {
            let vt = r.u8()?;
            r.u32()?;
            let n = r.u32()? as usize;
            if n > r.left() {
                return err("bad list length");
            }
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                v.push(value(r, vt, wide)?);
            }
            Value::List(v)
        }
        POINTER | EMBED => {
            let class_hash = r.u32()?;
            if class_hash == 0 {
                return Ok(Value::None);
            }
            let size = r.u32()? as usize;
            let end = r.pos + size;
            let f = fields(r, wide)?;
            r.seek(end);
            Value::Struct(Box::new(Struct { class_hash, fields: f }))
        }
        OPTION => {
            let vt = r.u8()?;
            if r.u8()? != 0 { value(r, vt, wide)? } else { Value::None }
        }
        MAP => {
            let (kt, vt) = (r.u8()?, r.u8()?);
            r.u32()?;
            let n = r.u32()? as usize;
            if n > r.left() {
                return err("bad map length");
            }
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                let k = value(r, kt, wide)?;
                v.push((k, value(r, vt, wide)?));
            }
            Value::Map(v)
        }
        t => return err(format!("Unknown bin value type {t}")),
    })
}

/// What a skinN.bin says the model is made of.
#[derive(Debug, Clone)]
pub struct SkinInfo {
    pub skeleton: Option<FileRef>,
    pub simple_skin: FileRef,
    pub texture: Option<FileRef>,
    pub hidden: Vec<String>,
    pub overrides: Vec<(String, FileRef)>,
}

fn is_tex(v: &Value) -> bool {
    v.str().map(|s| {
        let l = s.to_lowercase();
        l.ends_with(".tex") || l.ends_with(".dds")
    }) == Some(true)
}

/// The diffuse texture of a material entry (bin.js materialDiffuse).
fn material_diffuse(fields: &Fields) -> Option<FileRef> {
    let Some(Value::List(samplers)) = fields.get(&fnv1a("samplerValues")) else { return None };
    let mut first = None;
    for s in samplers.iter().filter_map(Value::as_struct) {
        let Some(path) = s.fields.get(&fnv1a("texturePath")).filter(|v| is_tex(v)) else { continue };
        let name = s
            .fields
            .get(&fnv1a("textureName"))
            .or_else(|| s.fields.get(&fnv1a("samplerName")))
            .and_then(Value::str)
            .unwrap_or("")
            .to_lowercase()
            .replace('_', "");
        let path = FileRef::from(path);
        if ["diffuse", "basecolor", "maintex", "albedo"].iter().any(|k| name.contains(k)) {
            return path;
        }
        if first.is_none() {
            first = path;
        }
    }
    first
}

impl Bin {
    /// bin.js extractSkinInfo.
    pub fn skin_info(&self) -> Option<SkinInfo> {
        let mut materials: HashMap<u64, FileRef> = HashMap::new();
        for e in &self.entries {
            if let Some(t) = material_diffuse(&e.fields) {
                materials.insert(e.path_hash as u64, t);
            }
        }
        let f_material = fnv1a("material");
        let f_texture = fnv1a("texture");
        for e in &self.entries {
            let Some(smp) = e.fields.get(&fnv1a("skinMeshProperties")).and_then(Value::as_struct) else { continue };
            let f = &smp.fields;
            let get_ref = |h: u32| f.get(&h).and_then(FileRef::from);
            let Some(simple_skin) = get_ref(fnv1a("simpleSkin")) else { continue };
            let mut texture = get_ref(f_texture);
            if texture.is_none() {
                texture = f.get(&f_material).and_then(Value::key).and_then(|k| materials.get(&k).cloned());
            }
            let hidden = f
                .get(&fnv1a("initialSubmeshToHide"))
                .and_then(Value::str)
                .unwrap_or("")
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            let mut overrides = Vec::new();
            if let Some(Value::List(list)) = f.get(&fnv1a("materialOverride")) {
                for o in list.iter().filter_map(Value::as_struct) {
                    let Some(submesh) = o.fields.get(&fnv1a("submesh")).and_then(Value::str).filter(|s| !s.is_empty()) else { continue };
                    let tex = o
                        .fields
                        .get(&f_texture)
                        .and_then(FileRef::from)
                        .or_else(|| o.fields.get(&f_material).and_then(Value::key).and_then(|k| materials.get(&k).cloned()));
                    if let Some(t) = tex {
                        overrides.push((submesh.to_string(), t));
                    }
                }
            }
            return Some(SkinInfo { skeleton: get_ref(fnv1a("skeleton")), simple_skin, texture, hidden, overrides });
        }
        None
    }
}

/// One clip of an animation graph bin (bin.js extractAnimationClips).
#[derive(Debug, Clone)]
pub struct ClipRef {
    /// FNV-1a hash of the clip name ("Idle1"), 0 when unknown.
    pub key: u32,
    /// The .anm: a path, or (newer bins) its xxh64 path hash.
    pub file: FileRef,
}

impl Bin {
    /// Clips of an animation graph (mClipDataMap → mAnimationResourceData.mAnimationFilePath).
    pub fn animation_clips(&self) -> Vec<ClipRef> {
        let (f_map, f_res, f_path) = (fnv1a("mClipDataMap"), fnv1a("mAnimationResourceData"), fnv1a("mAnimationFilePath"));
        let mut out = Vec::new();
        for e in &self.entries {
            let Some(Value::Map(map)) = e.fields.get(&f_map) else { continue };
            for (k, v) in map {
                let r = v.as_struct().and_then(|s| s.fields.get(&f_res)).and_then(Value::as_struct).and_then(|s| s.fields.get(&f_path));
                let file = match r {
                    Some(Value::Str(s)) => FileRef::Path(s.clone()),
                    Some(Value::File(h)) | Some(Value::U(h)) => FileRef::Hash(*h),
                    Some(Value::I(i)) => FileRef::Hash(*i as u64),
                    _ => continue,
                };
                // JS: a number key (u8..u32, hash) counts; a 64-bit one does not
                let key = match k {
                    Value::Hash(h) | Value::U(h) if *h <= u32::MAX as u64 => *h as u32,
                    Value::Link(l) => *l,
                    Value::I(i) if *i >= i32::MIN as i64 && *i <= u32::MAX as i64 => *i as u32,
                    _ => 0,
                };
                out.push(ClipRef { key, file });
            }
        }
        out
    }

    /// Every distinct string ending in .anm anywhere in the bin, in file order (bin.js extractAnimationPaths).
    pub fn animation_paths(&self) -> Vec<String> {
        fn walk(v: &Value, out: &mut Vec<String>) {
            match v {
                Value::Str(s) => {
                    if s.to_lowercase().ends_with(".anm") && !out.contains(s) {
                        out.push(s.clone());
                    }
                }
                Value::List(l) => l.iter().for_each(|x| walk(x, out)),
                Value::Map(m) => m.iter().for_each(|(k, x)| {
                    walk(k, out);
                    walk(x, out)
                }),
                Value::Struct(s) => s.fields.values().for_each(|x| walk(x, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for e in &self.entries {
            for v in e.fields.values() {
                walk(v, &mut out);
            }
        }
        out
    }
}

/// Hash → name for the clip names champions commonly use ("Idle1", "Spell3_To_Run", …) (bin.js knownClipNames).
pub fn known_clip_names() -> &'static HashMap<u32, String> {
    static NAMES: std::sync::OnceLock<HashMap<u32, String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let bases = [
            "Idle", "Run", "Attack", "Crit", "Spell", "Channel", "Recall", "Death", "Dance", "Joke", "Taunt", "Laugh", "Respawn", "Spawn", "Homeguard",
            "Knockup", "Stunned", "Windown", "Passive",
        ];
        let tails = [
            "", "_Base", "_In", "_Out", "_Loop", "_To_Idle", "_ToIdle", "_To_Run", "_ToRun", "_Into_Idle", "_Winddown", "_Wndup", "_Windup", "_Var1",
            "_Var2", "_Sway", "_Enter", "_Exit", "_Frenzy", "_Fast", "_Haste", "_Slow", "_Homeguard", "_Short", "_Cast", "_Hit", "_Dash", "_Ally",
            "_Transform", "_Upper", "_Lower", "_Start", "_End", "_Intro", "_Idle",
        ];
        let mut m = HashMap::new();
        for b in bases {
            for n in ["", "1", "2", "3", "4", "5", "6"] {
                for t in tails {
                    let name = format!("{b}{n}{t}");
                    m.entry(fnv1a(&name)).or_insert(name);
                }
            }
        }
        m
    })
}

/// The diffuse texture of a map material (env.js textureOf): a lowercased path or a 16-digit hash.
/// The first sampler named like diffuse/color wins, else the first sampler with a texture.
pub fn map_material_texture(fields: &Fields) -> Option<String> {
    let Some(Value::List(samplers)) = fields.get(&fnv1a("samplerValues")) else { return None };
    let (f_path, f_name) = (fnv1a("texturePath"), fnv1a("textureName"));
    let mut first = None;
    for s in samplers.iter().filter_map(Value::as_struct) {
        let r = match s.fields.get(&f_path) {
            Some(Value::Str(p)) if !p.is_empty() => p.to_lowercase(),
            Some(Value::File(h)) | Some(Value::U(h)) => format!("{h:016x}"),
            Some(Value::I(i)) => format!("{:016x}", *i as u64),
            _ => continue,
        };
        let name = match s.fields.get(&f_name) {
            Some(Value::Str(n)) => n.to_lowercase(),
            _ => String::new(),
        };
        if name.contains("diffuse") || name.contains("color") {
            return Some(r);
        }
        if first.is_none() {
            first = Some(r);
        }
    }
    first
}
