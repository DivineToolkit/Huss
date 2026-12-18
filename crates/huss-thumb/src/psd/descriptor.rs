//! Photoshop action descriptors (ag-psd descriptor.js readDescriptorStructure / readOSType).

use super::reader::{R, Reader};

#[derive(Debug, Clone)]
pub enum D {
    Obj(Obj),
    List(Vec<D>),
    Double(f64),
    /// unit name as ag-psd ("Pixels", "Percent", "Angle"...) and value
    Units(&'static str, f64),
    Text(String),
    /// "type.value"
    Enum(String),
    Long(i32),
    Comp,
    Bool(bool),
    Class,
    Str(String),
    Raw(Vec<u8>),
    Ref,
    ObAr,
    Path,
}

#[derive(Debug, Clone, Default)]
pub struct Obj {
    pub class_id: String,
    pub items: Vec<(String, D)>,
}

impl Obj {
    /// The value of a key (the last one, as a JS object assignment keeps).
    pub fn get(&self, k: &str) -> Option<&D> {
        self.items.iter().rev().find(|(key, _)| key == k).map(|(_, v)| v)
    }
    pub fn has(&self, k: &str) -> bool {
        self.get(k).is_some()
    }
    pub fn obj(&self, k: &str) -> Option<&Obj> {
        match self.get(k) {
            Some(D::Obj(o)) => Some(o),
            _ => None,
        }
    }
    pub fn num(&self, k: &str) -> Option<f64> {
        match self.get(k) {
            Some(D::Double(v)) => Some(*v),
            Some(D::Long(v)) => Some(*v as f64),
            _ => None,
        }
    }
    pub fn truthy(&self, k: &str) -> bool {
        match self.get(k) {
            Some(D::Bool(b)) => *b,
            Some(D::Long(v)) => *v != 0,
            Some(D::Double(v)) => *v != 0.0,
            Some(_) => true,
            None => false,
        }
    }
}

fn unit_name(u: &str) -> R<&'static str> {
    Ok(match u {
        "#Ang" => "Angle",
        "#Rsl" => "Density",
        "#Rlt" => "Distance",
        "#Nne" => "None",
        "#Prc" => "Percent",
        "#Pxl" => "Pixels",
        "#Mlm" => "Millimeters",
        "#Pnt" => "Points",
        "RrPi" => "Picas",
        "RrIn" => "Inches",
        "RrCm" => "Centimeters",
        _ => return Err(format!("PSD: invalid units {u}")),
    })
}

fn ascii_or_class(r: &mut Reader) -> R<String> {
    let len = r.i32()?;
    let n = if len == 0 { 4 } else { len.max(0) as usize };
    r.latin1(n)
}

fn class_structure(r: &mut Reader) -> R<String> {
    r.unicode()?;
    ascii_or_class(r)
}

pub fn read_descriptor(r: &mut Reader, depth: u32) -> R<Obj> {
    if depth > 100 {
        return Err("PSD: descriptor nested too deeply".into());
    }
    let class_id = class_structure(r)?;
    let n = r.u32()?;
    let mut items = Vec::new();
    for _ in 0..n {
        let key = ascii_or_class(r)?;
        let ty = r.sig()?;
        let v = read_os_type(r, &ty, depth + 1)?;
        items.push((key, v));
    }
    Ok(Obj { class_id, items })
}

fn read_reference(r: &mut Reader) -> R<()> {
    let n = r.i32()?;
    for _ in 0..n {
        let ty = r.sig()?;
        match ty.as_str() {
            "prop" => {
                class_structure(r)?;
                ascii_or_class(r)?;
            }
            "Clss" => {
                class_structure(r)?;
            }
            "Enmr" => {
                class_structure(r)?;
                ascii_or_class(r)?;
                ascii_or_class(r)?;
            }
            "rele" => {
                class_structure(r)?;
                r.u32()?;
            }
            "Idnt" | "indx" => {
                r.i32()?;
            }
            "name" => {
                class_structure(r)?;
                r.unicode()?;
            }
            _ => return Err(format!("PSD: invalid descriptor reference type {ty}")),
        }
    }
    Ok(())
}

fn read_os_type(r: &mut Reader, ty: &str, depth: u32) -> R<D> {
    if depth > 100 {
        return Err("PSD: descriptor nested too deeply".into());
    }
    Ok(match ty {
        "obj " => {
            read_reference(r)?;
            D::Ref
        }
        "Objc" | "GlbO" => D::Obj(read_descriptor(r, depth + 1)?),
        "VlLs" => {
            let n = r.i32()?;
            let mut items = Vec::new();
            for _ in 0..n.max(0) {
                let t = r.sig()?;
                items.push(read_os_type(r, &t, depth + 1)?);
            }
            D::List(items)
        }
        "doub" => D::Double(r.f64()?),
        "UntF" => {
            let u = r.sig()?;
            let v = r.f64()?;
            D::Units(unit_name(&u)?, v)
        }
        "UnFl" => {
            let u = r.sig()?;
            let v = r.f32()? as f64;
            D::Units(unit_name(&u)?, v)
        }
        "TEXT" => D::Text(r.unicode()?),
        "enum" => {
            let t = ascii_or_class(r)?;
            let v = ascii_or_class(r)?;
            D::Enum(format!("{t}.{v}"))
        }
        "long" => D::Long(r.i32()?),
        "comp" => {
            r.u32()?;
            r.u32()?;
            D::Comp
        }
        "bool" => D::Bool(r.u8()? != 0),
        "type" | "GlbC" => {
            class_structure(r)?;
            D::Class
        }
        "alis" => {
            let n = r.i32()?;
            D::Str(r.latin1(n.max(0) as usize)?)
        }
        "tdta" => {
            let n = r.i32()?;
            if n < 0 || n as usize > r.len() - r.pos {
                return Err(format!("PSD: invalid tdta length {n}"));
            }
            D::Raw(r.bytes(n as usize)?.to_vec())
        }
        "ObAr" => {
            r.i32()?;
            r.unicode()?;
            ascii_or_class(r)?;
            let n = r.i32()?;
            for _ in 0..n.max(0) {
                ascii_or_class(r)?;
                r.sig()?;
                r.sig()?;
                let c = r.i32()?;
                for _ in 0..c.max(0) {
                    r.f64()?;
                }
            }
            D::ObAr
        }
        "Pth " => {
            r.i32()?;
            r.sig()?;
            r.i32_le()?;
            let chars = r.i32_le()?;
            r.utf16(chars.max(0) as usize, true)?;
            D::Path
        }
        _ => return Err(format!("PSD: invalid descriptor OSType {ty} at 0x{:x}", r.pos)),
    })
}

pub fn read_version_and_descriptor(r: &mut Reader) -> R<Obj> {
    let v = r.u32()?;
    if v != 16 {
        return Err(format!("PSD: invalid descriptor version {v}"));
    }
    read_descriptor(r, 0)
}

/* ---------- value helpers (ag-psd parsePercent / parseAngle / parseUnits / createEnum decode) ---------- */

pub fn percent(d: Option<&D>) -> R<f64> {
    match d {
        None => Ok(1.0),
        Some(D::Units("Percent", v)) => Ok(v / 100.0),
        Some(other) => Err(format!("PSD: invalid percent {other:?}")),
    }
}
pub fn angle(d: Option<&D>) -> R<f64> {
    match d {
        None => Ok(0.0),
        Some(D::Units("Angle", v)) => Ok(*v),
        Some(other) => Err(format!("PSD: invalid angle {other:?}")),
    }
}
/// A size in pixels as effectsOf's px(): {value} → value, a plain number → it.
pub fn units_value(d: Option<&D>) -> f64 {
    match d {
        Some(D::Units(_, v)) => *v,
        Some(D::Double(v)) => *v,
        Some(D::Long(v)) => *v as f64,
        _ => 0.0,
    }
}

/// ag-psd createEnum(...).decode: 'Type.Value' → the readable name, `def` when it has no value part.
pub fn decode_enum(d: Option<&D>, def: &'static str, map: &[(&'static str, &'static str)]) -> R<String> {
    let s = match d {
        Some(D::Enum(s)) => s.as_str(),
        Some(D::Text(s)) | Some(D::Str(s)) => s.as_str(),
        _ => return Ok(def.to_string()),
    };
    let value = s.split('.').nth(1).unwrap_or("");
    if value.is_empty() {
        return Ok(def.to_string());
    }
    if let Some((k, _)) = map.iter().find(|(_, v)| *v == value) {
        return Ok(k.to_string());
    }
    if let Some((k, _)) = map.iter().find(|(k, _)| *k == value) {
        return Ok(k.to_string());
    }
    let mut spaced = String::new();
    for c in value.chars() {
        if c.is_ascii_uppercase() {
            spaced.push(' ');
        }
        spaced.push(c.to_ascii_lowercase());
    }
    if let Some((k, _)) = map.iter().find(|(k, _)| *k == spaced) {
        return Ok(k.to_string());
    }
    Err(format!("PSD: unrecognized enum value {s}"))
}

pub const BLNM: &[(&str, &str)] = &[
    ("normal", "Nrml"),
    ("dissolve", "Dslv"),
    ("darken", "Drkn"),
    ("multiply", "Mltp"),
    ("color burn", "CBrn"),
    ("linear burn", "linearBurn"),
    ("darker color", "darkerColor"),
    ("lighten", "Lghn"),
    ("screen", "Scrn"),
    ("color dodge", "CDdg"),
    ("linear dodge", "linearDodge"),
    ("lighter color", "lighterColor"),
    ("overlay", "Ovrl"),
    ("soft light", "SftL"),
    ("hard light", "HrdL"),
    ("vivid light", "vividLight"),
    ("linear light", "linearLight"),
    ("pin light", "pinLight"),
    ("hard mix", "hardMix"),
    ("difference", "Dfrn"),
    ("exclusion", "Xclu"),
    ("subtract", "blendSubtraction"),
    ("divide", "blendDivide"),
    ("hue", "H   "),
    ("saturation", "Strt"),
    ("color", "Clr "),
    ("luminosity", "Lmns"),
    ("linear height", "linearHeight"),
    ("height", "Hght"),
    ("subtraction", "Sbtr"),
    ("pass through", "passThrough"),
];
pub const IGSR: &[(&str, &str)] = &[("edge", "SrcE"), ("center", "SrcC")];
pub const GRDT: &[(&str, &str)] = &[("linear", "Lnr "), ("radial", "Rdl "), ("angle", "Angl"), ("reflected", "Rflc"), ("diamond", "Dmnd")];
pub const FSTL: &[(&str, &str)] = &[("outside", "OutF"), ("center", "CtrF"), ("inside", "InsF")];

/// An RGB colour descriptor as ag-psd parseColor gives it (r, g, b may be fractions); None for other spaces.
pub fn color(d: Option<&D>) -> Option<[f64; 3]> {
    let o = match d {
        Some(D::Obj(o)) => o,
        _ => return None,
    };
    if o.has("H   ") {
        // HSB: converted only so the round-trip has something; the templates use RGB
        return None;
    }
    if o.has("Rd  ") {
        return Some([o.num("Rd  ").unwrap_or(f64::NAN), o.num("Grn ").unwrap_or(f64::NAN), o.num("Bl  ").unwrap_or(f64::NAN)]);
    }
    None
}
