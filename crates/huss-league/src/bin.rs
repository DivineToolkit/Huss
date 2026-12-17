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

#[derive(Debug, Clone)]
pub struct Struct {
    pub class_hash: u32,
    pub fields: HashMap<u32, Value>,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub class_hash: u32,
    pub path_hash: u32,
    pub fields: HashMap<u32, Value>,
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

fn fields(r: &mut Reader, wide: bool) -> Result<HashMap<u32, Value>> {
    let n = r.u16()?;
    let mut out = HashMap::with_capacity(n as usize);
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
fn material_diffuse(fields: &HashMap<u32, Value>) -> Option<FileRef> {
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
