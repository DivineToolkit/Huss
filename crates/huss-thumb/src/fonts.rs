//! Fonts: a PostScript name ("Goldich-SemiBoldItalic") to its file (thumbtemplate.js fontFile), loading, shaping
//! (rustybuzz: kerning and ligatures as a browser's HarfBuzz does), measuring like canvas measureText and the
//! words as a filled path.

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tiny_skia::{Path as SkPath, PathBuilder};

/// A loaded font file.
pub struct FontData {
    pub path: PathBuf,
    pub data: Vec<u8>,
    pub index: u32,
}

/// Where fonts are looked for: the app's templates/fonts, the user's fonts, Windows' fonts.
#[derive(Clone)]
pub struct FontBook {
    dirs: Vec<PathBuf>,
    loaded: Arc<Mutex<HashMap<String, Option<Arc<FontData>>>>>,
    /// (normalised name, the name as written, its name-table id, file) for every font file found.
    names: Arc<Mutex<Option<Vec<(String, String, u16, PathBuf)>>>>,
    /// Where those names are kept between runs.
    cache: Option<PathBuf>,
}

/// A font file's names as kept on disk: good as long as its size and time are the same.
#[derive(Serialize, Deserialize)]
struct Known {
    path: PathBuf,
    size: u64,
    time: u64,
    /// (name-table id, name); none for a file that is not a font.
    names: Vec<(u16, String)>,
}
/// The kept file's layout: another number means it is made anew.
const KNOWN: u32 = 1;

/// The names in a font file, reading its name table only (a folder of fonts is gigabytes). Empty when it is no font.
fn names_in(path: &Path) -> std::io::Result<Vec<(u16, String)>> {
    let mut f = std::fs::File::open(path)?;
    let mut read = |at: u64, n: usize| -> std::io::Result<Vec<u8>> {
        let mut b = vec![0; n];
        f.seek(SeekFrom::Start(at))?;
        f.read_exact(&mut b)?;
        Ok(b)
    };
    let be = |b: &[u8]| b.iter().fold(0u64, |v, x| v << 8 | *x as u64);
    let mut base = 0;
    let mut head = read(0, 12)?;
    if &head[..4] == b"ttcf" {
        base = be(&read(12, 4)?);
        head = read(base, 12)?;
    }
    if ![&[0, 1, 0, 0], b"OTTO", b"true"].contains(&<&[u8; 4]>::try_from(&head[..4]).unwrap()) {
        return Ok(Vec::new());
    }
    let tables = read(base + 12, be(&head[4..6]) as usize * 16)?;
    let table = |tag: &[u8]| tables.chunks_exact(16).find(|t| &t[..4] == tag).map(|t| (be(&t[8..12]), be(&t[12..16]) as usize));
    // what a font cannot do without
    let (Some((at, n)), true) = (table(b"name"), [b"head", b"hhea", b"maxp"].iter().all(|t| table(*t).is_some())) else { return Ok(Vec::new()) };
    let name = read(at, n.min(1 << 24))?;
    let mut out: Vec<(u16, String)> = Vec::new();
    for n in ttf_parser::name::Table::parse(&name).into_iter().flat_map(|t| t.names) {
        if matches!(n.name_id, 1 | 4 | 6 | 16 | 21) {
            if let Some(s) = n.to_string().filter(|s| !out.iter().any(|(i, o)| *i == n.name_id && o == s)) {
                out.push((n.name_id, s));
            }
        }
    }
    Ok(out)
}

fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect()
}

impl FontBook {
    /// `app_fonts`: the app's templates/fonts folder.
    pub fn new(app_fonts: PathBuf) -> FontBook {
        let mut dirs = vec![app_fonts];
        if let Ok(l) = std::env::var("LOCALAPPDATA") {
            dirs.push(Path::new(&l).join("Microsoft").join("Windows").join("Fonts"));
        } else {
            dirs.push(PathBuf::from("Microsoft").join("Windows").join("Fonts"));
        }
        dirs.push(Path::new(&std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts"));
        FontBook::with_dirs(dirs)
    }
    pub fn with_dirs(dirs: Vec<PathBuf>) -> FontBook {
        FontBook { dirs, loaded: Default::default(), names: Default::default(), cache: None }
    }
    /// Keeps the names of the installed fonts in this file between runs.
    pub fn kept_in(mut self, file: PathBuf) -> FontBook {
        self.cache = Some(file);
        self
    }

    /// The names of every font file there is: from the kept list where the file is as it was, else read from it.
    fn read_names(&self) -> Vec<(String, String, u16, PathBuf)> {
        let mut files = Vec::new();
        for d in &self.dirs {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let path = e.path();
                let ext = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                if ext != "ttf" && ext != "otf" {
                    continue;
                }
                let m = e.metadata().ok();
                let time = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_nanos() as u64);
                files.push(Known { path, size: m.map_or(0, |m| m.len()), time, names: Vec::new() });
            }
        }
        let kept = self.cache.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice::<(u32, Vec<Known>)>(&b).ok());
        let kept: HashMap<PathBuf, Known> = kept.filter(|(v, _)| *v == KNOWN).map(|(_, l)| l).unwrap_or_default().into_iter().map(|k| (k.path.clone(), k)).collect();
        let had = kept.len();
        let read: usize = files
            .par_iter_mut()
            .map(|f| match kept.get(&f.path).filter(|k| k.size == f.size && k.time == f.time) {
                Some(k) => {
                    f.names = k.names.clone();
                    0
                }
                None => {
                    match names_in(&f.path) {
                        Ok(n) => f.names = n,
                        // in use or going away: looked at again next time
                        Err(_) => f.time = 0,
                    }
                    1
                }
            })
            .sum();
        if let Some(p) = self.cache.as_ref().filter(|_| read > 0 || had != files.len()) {
            let tmp = p.with_extension("tmp");
            let _ = p.parent().map(std::fs::create_dir_all);
            let saved = serde_json::to_vec(&(KNOWN, &files)).map_err(std::io::Error::from).and_then(|b| std::fs::write(&tmp, b)).and_then(|_| std::fs::rename(&tmp, p));
            if saved.is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
        files.into_iter().flat_map(|f| f.names.into_iter().map(move |(id, s)| (norm(&s), s, id, f.path.clone()))).collect()
    }

    /// The installed file for a PostScript name (thumbtemplate.js fontFile): the name and the file stem reduced to
    /// [a-z0-9]; a stem equal to or ending with the name, the shortest wins; then again without a trailing "regular".
    pub fn font_file(&self, name: &str) -> Option<PathBuf> {
        let full = norm(name);
        if full.is_empty() {
            return None;
        }
        self.find(&full).or_else(|| full.strip_suffix("regular").and_then(|s| self.find(s)))
    }
    fn find(&self, want: &str) -> Option<PathBuf> {
        let mut best: Option<(PathBuf, usize)> = None;
        for d in &self.dirs {
            let Ok(rd) = std::fs::read_dir(d) else { continue };
            let mut list: Vec<_> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            list.sort();
            for f in list {
                let lower = f.to_lowercase();
                let Some(stem) = lower.strip_suffix(".otf").or_else(|| lower.strip_suffix(".ttf")) else { continue };
                let stem = norm(stem);
                if stem == want || stem.ends_with(want) {
                    if best.as_ref().is_none_or(|b| stem.len() < b.1) {
                        best = Some((d.join(&f), stem.len()));
                    }
                }
            }
        }
        best.map(|b| b.0)
    }

    /// A font by family or full name from the font files' name tables (what a browser finds for a system font
    /// named in CSS, such as "Segoe UI Black").
    pub fn system_font(&self, name: &str) -> Option<PathBuf> {
        let want = norm(name);
        let mut names = self.names.lock().unwrap();
        let names = names.get_or_insert_with(|| self.read_names());
        // a full name first, then the family (regular style)
        names.iter().find(|(n, ..)| *n == want).map(|(.., p)| p.clone())
    }

    /// Every installed font by its full name ("Arial Bold Italic"), sorted, for the editor's font list.
    pub fn installed(&self) -> Vec<String> {
        self.system_font(""); // reads the font folders once
        let names = self.names.lock().unwrap();
        let mut out: Vec<String> = names.iter().flatten().filter(|(_, s, id, _)| *id == 4 && !s.starts_with(['.', '@'])).map(|(_, s, ..)| s.clone()).collect();
        out.sort_by_key(|s| s.to_lowercase());
        out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        out
    }

    /// The font for a PostScript name: its file, else a system font of that name; None when neither is there
    /// (the JS drew those in Georgia: see `get_or_fallback`).
    pub fn get(&self, name: &str) -> Option<Arc<FontData>> {
        if let Some(f) = self.loaded.lock().unwrap().get(name) {
            return f.clone();
        }
        let path = self.font_file(name).or_else(|| self.system_font(name));
        let font = path.and_then(|p| {
            let data = std::fs::read(&p).ok()?;
            ttf_parser::Face::parse(&data, 0).ok()?;
            Some(Arc::new(FontData { path: p, data, index: 0 }))
        });
        self.loaded.lock().unwrap().insert(name.to_string(), font.clone());
        font
    }
    /// The font, or Georgia in its place (thumbnail.js: a missing font is drawn in a stand-in).
    pub fn get_or_fallback(&self, name: Option<&str>) -> Option<Arc<FontData>> {
        name.and_then(|n| self.get(n)).or_else(|| self.get("Georgia")).or_else(|| self.get("Arial"))
    }
    /// The PSD's fonts that are not installed.
    pub fn missing<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for n in names {
            if self.font_file(n).is_none() && !out.iter().any(|x| x == n) {
                out.push(n.to_string());
            }
        }
        out
    }
}

/// Words set in a font at a size: the glyphs placed (canvas fillText at 0,0, alphabetic baseline, left aligned).
pub struct Shaped {
    /// (glyph id, pen x, pen y offset) in px; y down.
    pub glyphs: Vec<(u16, f64, f64)>,
    /// measureText().width
    pub width: f64,
    scale: f64,
}

/// measureText's actual bounding box (px, relative to the drawing point).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Metrics {
    pub width: f64,
    pub left: f64,
    pub right: f64,
    pub ascent: f64,
    pub descent: f64,
}

pub fn shape(font: &FontData, text: &str, size: f64, letter_spacing: f64) -> Shaped {
    let Some(face) = rustybuzz::Face::from_slice(&font.data, font.index) else {
        return Shaped { glyphs: Vec::new(), width: 0.0, scale: 0.0 };
    };
    let upem = face.units_per_em() as f64;
    let scale = size / upem;
    let mut buf = rustybuzz::UnicodeBuffer::new();
    buf.push_str(text);
    // letter spacing turns ligatures off (as CSS does)
    let feats: Vec<rustybuzz::Feature> = if letter_spacing != 0.0 {
        ["liga", "clig", "dlig", "calt"].iter().map(|t| rustybuzz::Feature::new(ttf_parser::Tag::from_bytes(t.as_bytes().try_into().unwrap()), 0, ..)).collect()
    } else {
        Vec::new()
    };
    let out = rustybuzz::shape(&face, &feats, buf);
    let mut pen = 0.0;
    let mut glyphs = Vec::new();
    for (info, pos) in out.glyph_infos().iter().zip(out.glyph_positions()) {
        glyphs.push((info.glyph_id as u16, pen + pos.x_offset as f64 * scale, -(pos.y_offset as f64) * scale));
        pen += pos.x_advance as f64 * scale + letter_spacing;
    }
    Shaped { glyphs, width: pen, scale }
}

impl Shaped {
    /// The ink box like Chrome's measureText: each glyph's outline box rounded out to whole pixels (Skia's glyph
    /// bounds), placed at its pen position.
    pub fn metrics(&self, font: &FontData) -> Metrics {
        let mut m = Metrics { width: self.width, ..Default::default() };
        let Ok(face) = ttf_parser::Face::parse(&font.data, font.index) else { return m };
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for &(g, px, py) in &self.glyphs {
            let mut bb = BoundsSink::default();
            if face.outline_glyph(ttf_parser::GlyphId(g), &mut bb).is_none() || !bb.any {
                continue;
            }
            let gx0 = (bb.x0 * self.scale).floor();
            let gx1 = (bb.x1 * self.scale).ceil();
            let gy0 = (-bb.y1 * self.scale).floor();
            let gy1 = (-bb.y0 * self.scale).ceil();
            x0 = x0.min(px + gx0);
            x1 = x1.max(px + gx1);
            y0 = y0.min(py + gy0);
            y1 = y1.max(py + gy1);
        }
        if x0 <= x1 {
            m.left = -x0;
            m.right = x1;
            m.ascent = -y0;
            m.descent = y1;
        }
        m
    }

    /// The words' outlines as one path in text space (px, y down).
    pub fn path(&self, font: &FontData) -> Option<SkPath> {
        let face = ttf_parser::Face::parse(&font.data, font.index).ok()?;
        let mut pb = PathBuilder::new();
        for &(g, px, py) in &self.glyphs {
            let mut sink = PathSink { pb: &mut pb, s: self.scale, x: px, y: py };
            face.outline_glyph(ttf_parser::GlyphId(g), &mut sink);
        }
        pb.finish()
    }
}

#[derive(Default)]
struct BoundsSink {
    any: bool,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    cx: f64,
    cy: f64,
}
impl BoundsSink {
    fn pt(&mut self, x: f64, y: f64) {
        if !self.any {
            self.any = true;
            self.x0 = x;
            self.x1 = x;
            self.y0 = y;
            self.y1 = y;
        }
        self.x0 = self.x0.min(x);
        self.x1 = self.x1.max(x);
        self.y0 = self.y0.min(y);
        self.y1 = self.y1.max(y);
    }
    /// tight bounds of a curve: sampled finely (control points can sit outside the ink)
    fn curve(&mut self, f: impl Fn(f64) -> (f64, f64)) {
        for i in 1..=16 {
            let (x, y) = f(i as f64 / 16.0);
            self.pt(x, y);
        }
    }
}
impl ttf_parser::OutlineBuilder for BoundsSink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.cx = x as f64;
        self.cy = y as f64;
        self.pt(self.cx, self.cy);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.cx = x as f64;
        self.cy = y as f64;
        self.pt(self.cx, self.cy);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x0, y0) = (self.cx, self.cy);
        let (x1, y1, x, y) = (x1 as f64, y1 as f64, x as f64, y as f64);
        self.curve(|t| {
            let u = 1.0 - t;
            (u * u * x0 + 2.0 * u * t * x1 + t * t * x, u * u * y0 + 2.0 * u * t * y1 + t * t * y)
        });
        self.cx = x;
        self.cy = y;
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x0, y0) = (self.cx, self.cy);
        let (x1, y1, x2, y2, x, y) = (x1 as f64, y1 as f64, x2 as f64, y2 as f64, x as f64, y as f64);
        self.curve(|t| {
            let u = 1.0 - t;
            (
                u * u * u * x0 + 3.0 * u * u * t * x1 + 3.0 * u * t * t * x2 + t * t * t * x,
                u * u * u * y0 + 3.0 * u * u * t * y1 + 3.0 * u * t * t * y2 + t * t * t * y,
            )
        });
        self.cx = x;
        self.cy = y;
    }
    fn close(&mut self) {}
}

struct PathSink<'a> {
    pb: &'a mut PathBuilder,
    s: f64,
    x: f64,
    y: f64,
}
impl PathSink<'_> {
    fn p(&self, x: f32, y: f32) -> (f32, f32) {
        ((self.x + x as f64 * self.s) as f32, (self.y - y as f64 * self.s) as f32)
    }
}
impl ttf_parser::OutlineBuilder for PathSink<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (a, b) = self.p(x, y);
        self.pb.move_to(a, b);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (a, b) = self.p(x, y);
        self.pb.line_to(a, b);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b) = self.p(x1, y1);
        let (c, d) = self.p(x, y);
        self.pb.quad_to(a, b, c, d);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b) = self.p(x1, y1);
        let (c, d) = self.p(x2, y2);
        let (e, f) = self.p(x, y);
        self.pb.cubic_to(a, b, c, d, e, f);
    }
    fn close(&mut self) {
        self.pb.close();
    }
}
