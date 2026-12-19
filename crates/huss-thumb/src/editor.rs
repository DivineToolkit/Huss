//! The drawing half of the thumbnail editor (thumbnail.js): the template with the character in the RENDER layer,
//! a background picture, the dark shape behind the character (the background's mask), title styles and fitted
//! names, the added things, the finishing grade; layer boxes for picking, the layer list's small previews.

use crate::color::{hex_to_rgb, DESIGN};
use crate::compositor::{Compositor, Item, Replacement, Resources};
use crate::edits::{DarkEdit, Edits, Finish, LayerEdit};
use crate::extras::{finish_rows, grades, style_fx, Extra};
use crate::fonts::FontBook;
use crate::image::Rgba;
use crate::model::{Kind, Layer};
use crate::raster::*;
use crate::template::Template;
use crate::text::{Box2, Mat};
use serde::Serialize;
use std::collections::HashMap;

/// One template in the editor, with what it draws with kept between renders.
pub struct Session {
    pub game: String,
    pub key: String,
    comp: Compositor,
    res: Resources,
    versions: u64,
    made_key: String,
    oval: Option<(Canvas, f64, f64, f64, f64)>,
    /// The finished picture as last drawn (straight RGBA), its grade, and the part nobody was given yet (`view`).
    out: Vec<u8>,
    grade: Option<Finish>,
    unseen: Area,
    previews: HashMap<String, (String, Rgba)>,
}

fn is_render(l: &Layer) -> bool {
    l.name.to_lowercase().contains("render")
}

/// A layer as the editor lists it (for the layer list and picking).
#[derive(Debug, Clone, Serialize)]
pub struct LayerInfo {
    pub id: String,
    pub kind: String,
    pub name: String,
    /// The name people read (thumbnail.js layerLabel).
    pub label: String,
    /// "Added", "Text", "Character" or "Shape" (the editor's list sections); None for layers it does not list.
    pub section: Option<String>,
    pub hidden: bool,
    /// Where it is on the picture now (after its move), when it has a place.
    pub bounds: Option<Box2>,
}

impl Session {
    pub fn new(t: Template, fonts: FontBook) -> Session {
        let mut images = HashMap::new();
        let mut masks = HashMap::new();
        let mask_files: Vec<String> = t.model.flat().iter().filter_map(|l| l.mask.as_ref().map(|m| m.file.clone())).collect();
        for (f, img) in &t.images {
            if mask_files.contains(f) {
                masks.insert(f.clone(), Resources::mask_alpha_of(img));
            } else {
                images.insert(f.clone(), from_rgba(img));
            }
        }
        let res = Resources { images, masks, fonts, replace: HashMap::new(), made_mask: None, icon: None };
        Session { game: t.game, key: t.key, comp: Compositor::new(t.model), res, versions: 0, made_key: String::new(), oval: None, out: Vec::new(), grade: None, unseen: Area::default(), previews: HashMap::new() }
    }

    pub fn model(&self) -> &crate::model::Model {
        &self.comp.model
    }
    fn layers(&self) -> Vec<Layer> {
        self.comp.model.flat().into_iter().cloned().collect()
    }
    /// The layer the character goes in (name contains "render").
    pub fn render_layer(&self) -> Option<Layer> {
        self.layers().into_iter().find(is_render)
    }
    /// The background (a smart object named "BG"): its picture can be replaced, its mask is the dark shape.
    pub fn bg_layer(&self) -> Option<Layer> {
        self.layers().into_iter().find(|l| matches!(l.kind, Kind::Smart(_)) && l.name.eq_ignore_ascii_case("bg"))
    }
    /// The champion title (the text with styles) and the skin name (the other text).
    pub fn titles(&self) -> (Option<Layer>, Option<Layer>) {
        let texts: Vec<Layer> = self.layers().into_iter().filter(|l| l.text().is_some()).collect();
        let title = texts.iter().find(|l| l.text().unwrap().effects.is_some()).or(texts.first()).cloned();
        let sub = texts.iter().find(|l| Some(&l.id) != title.as_ref().map(|t| &t.id)).cloned();
        (title, sub)
    }
    /// The PSD's fonts that are not installed (drawn in Georgia).
    pub fn missing_fonts(&self) -> Vec<String> {
        let names: Vec<String> = self.layers().iter().filter_map(|l| l.text().and_then(|t| t.font.clone())).collect();
        self.res.fonts.missing(names.iter().map(|s| s.as_str()))
    }

    fn bump(&mut self) -> u64 {
        self.versions += 1;
        self.versions
    }
    /// The character (frame-sized straight RGBA, as rendered for 1920x1080), or None to show the template's own.
    pub fn set_character(&mut self, img: Option<&Rgba>) {
        let Some(r) = self.render_layer() else { return };
        match img {
            Some(i) => {
                let v = self.bump();
                self.res.replace.insert(r.id.clone(), Replacement { canvas: from_rgba(i), cover: false, version: v });
            }
            None => {
                self.res.replace.remove(&r.id);
            }
        }
        self.comp.invalidate(Some(&r.id));
    }
    pub fn has_character(&self) -> bool {
        self.render_layer().is_some_and(|r| self.res.replace.contains_key(&r.id))
    }
    /// A picture for the background (any size: it fills the frame), or None for the template's.
    pub fn set_background(&mut self, img: Option<&Rgba>) {
        let Some(b) = self.bg_layer() else { return };
        match img {
            Some(i) => {
                let v = self.bump();
                self.res.replace.insert(b.id.clone(), Replacement { canvas: from_rgba(i), cover: true, version: v });
            }
            None => {
                self.res.replace.remove(&b.id);
            }
        }
        self.comp.invalidate(Some(&b.id));
    }
    /// The champion icon for an added icon.
    pub fn set_icon(&mut self, img: Option<&Rgba>) {
        let v = self.bump();
        self.res.icon = img.map(|i| (from_rgba(i), v));
    }

    /* ---------- the dark shape ---------- */
    fn dark_mode(&self, de: &DarkEdit) -> String {
        de.mode.clone().filter(|m| !m.is_empty()).unwrap_or_else(|| if self.has_character() { "follow".into() } else { "oval".into() })
    }
    fn follow_key(&self, edits: &Edits) -> String {
        if self.bg_layer().is_none() {
            return String::new();
        }
        let de = edits.dark.clone().unwrap_or_default();
        let r = self.render_layer();
        let re = r.as_ref().map(|r| edits.get(&r.id)).unwrap_or_default();
        let mode = self.dark_mode(&de);
        let rv = r.as_ref().and_then(|r| self.res.replace.get(&r.id)).map(|x| x.version).unwrap_or(0);
        let follow = if mode == "follow" {
            format!("{},{},{},{},{},{}", rv, re.x.unwrap_or(0.0), re.y.unwrap_or(0.0), re.scale.unwrap_or(1.0), re.flip == Some(true), r.as_ref().is_some_and(|r| re.hidden.unwrap_or(r.hidden)))
        } else {
            String::new()
        };
        format!("{mode}|{:?}|{}|{}|{}|{}|{}|{}|{follow}", de.hidden == Some(true), de.amount.unwrap_or(1.0), de.soft.unwrap_or(0.85), de.spread.unwrap_or(0.7), de.x.unwrap_or(0.0), de.y.unwrap_or(0.0), de.scale.unwrap_or(1.0))
    }
    /// The character's placement as the Character layer's settings put it (charMatrix).
    fn char_matrix(re: &LayerEdit, w: f64, h: f64, k: f64) -> Mat {
        let s = re.scale.unwrap_or(1.0);
        let (x, y) = (re.x.unwrap_or(0.0), re.y.unwrap_or(0.0));
        if re.flip == Some(true) {
            Mat([-s * k, 0.0, 0.0, s * k, (x + w / 2.0 + (w / 2.0) * s) * k, (y + h / 2.0 - (h / 2.0) * s) * k])
        } else {
            Mat([s * k, 0.0, 0.0, s * k, (x + w / 2.0 - (w / 2.0) * s) * k, (y + h / 2.0 - (h / 2.0) * s) * k])
        }
    }
    /// How dark each place is from the character's outline, worked at 1/8 size (outlineDarkness).
    fn outline_darkness(&self, de: &DarkEdit, edits: &Edits, k: f64, w: f64, h: f64) -> (Canvas, f64) {
        let (sw, sh) = ((w * k).round() as u32, (h * k).round() as u32);
        let mut small = canvas(sw, sh);
        if let Some(r) = self.render_layer() {
            let re = edits.get(&r.id);
            if let Some(rep) = self.res.replace.get(&r.id) {
                if !re.hidden.unwrap_or(r.hidden) {
                    draw_rect(&mut small, &rep.canvas, Self::char_matrix(&re, w, h, k).sk(), 0.0, 0.0, w, h, BlendMode::SourceOver, 1.0, FilterQuality::Bilinear);
                }
            }
        }
        let sigma = 6.0 + de.soft.unwrap_or(0.85) * 24.0;
        let p = (sigma * 3.0).ceil();
        let base = padded(&small, p as u32);
        let mut soft = soft(&base, sigma, (0.0, 0.0), None, [0.0; 3], 1.0);
        let mut d = get_image_data(&soft);
        let top = 0.62 - de.spread.unwrap_or(0.7) * 0.46;
        for px in d.chunks_exact_mut(4) {
            let t = (px[3] as f64 / 255.0 / top).min(1.0);
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
            px[3] = crate::color::clamp_u8(crate::color::js_round(255.0 * t * t * (3.0 - 2.0 * t)));
        }
        put_image_data(&mut soft, &d);
        (blurred(&soft, 3.0, 0.0, 0.0), p)
    }
    /// The template's own oval: its mask turned around, black where the mask is (templateDarkness).
    fn template_darkness(&mut self) -> Option<(Canvas, f64, f64, f64, f64)> {
        if self.oval.is_none() {
            let b = self.bg_layer()?;
            let m = b.mask.as_ref()?;
            let src = self.res.masks.get(&m.file)?;
            let mut c = canvas(src.width(), src.height());
            fill_all(&mut c, [0.0; 3], 1.0, BlendMode::SourceOver);
            draw(&mut c, src, 0, 0, BlendMode::DestinationOut, 1.0);
            self.oval = Some((c, m.x as f64, m.y as f64, m.w as f64, m.h as f64));
        }
        self.oval.clone()
    }
    /// The background's mask put in place, made again when it would come out differently.
    fn follow_mask(&mut self, edits: &Edits) {
        let key = self.follow_key(edits);
        let Some(bg) = self.bg_layer() else {
            self.res.made_mask = None;
            return;
        };
        if key == self.made_key && self.res.made_mask.is_some() {
            return;
        }
        let full = self.dark_mask(edits);
        self.made_key = key.clone();
        self.res.made_mask = Some((bg.id.clone(), full, key));
    }
    /// The background's mask: white (shows) except where the dark shape is (followMask).
    fn dark_mask(&mut self, edits: &Edits) -> Plane {
        let (w, h) = (self.comp.w as f64, self.comp.h as f64);
        let de = edits.dark.clone().unwrap_or_default();
        let mode = self.dark_mode(&de);
        let mut full = Plane { w: self.comp.w as usize, h: self.comp.h as usize, a: vec![255; w as usize * h as usize] };
        if de.hidden == Some(true) {
            return full;
        }
        let s = de.scale.unwrap_or(1.0);
        let tf = Mat([s, 0.0, 0.0, s, de.x.unwrap_or(0.0) + w / 2.0 - (w / 2.0) * s, de.y.unwrap_or(0.0) + h / 2.0 - (h / 2.0) * s]);
        let alpha = de.amount.unwrap_or(1.0).clamp(0.0, 1.0) as f32;
        if mode == "follow" {
            let k = 1.0 / 8.0;
            let (o, pad) = self.outline_darkness(&de, edits, k, w, h);
            // drawn with a margin: the blur takes in what lies just outside the frame (as the canvas filter does)
            const MARGIN: usize = 24;
            let tf = Mat::ID.translate(MARGIN as f64, MARGIN as f64).mul(&tf).sk();
            let tf = tf.pre_concat(Transform::from_row((1.0 / k) as f32, 0.0, 0.0, (1.0 / k) as f32, (-pad / k) as f32, (-pad / k) as f32));
            let mut big = Plane::of(&o).enlarged(tf, full.w + 2 * MARGIN, full.h + 2 * MARGIN);
            big.blur(6.0);
            // taken out of the white (destination-out), by how much for each alpha
            let mut shades = canvas(256, 1);
            for (a, p) in shades.data_mut().chunks_exact_mut(4).enumerate() {
                p[3] = a as u8;
            }
            let mut left = canvas(256, 1);
            fill_all(&mut left, [255.0; 3], 1.0, BlendMode::SourceOver);
            draw(&mut left, &shades, 0, 0, BlendMode::DestinationOut, alpha);
            let left = Plane::of(&left).a;
            let fw = full.w;
            rows(&mut full.a, fw, |y, d| {
                for (y, d) in (y..).zip(d.chunks_exact_mut(fw)) {
                    for (d, a) in d.iter_mut().zip(&big.a[(y + MARGIN) * big.w + MARGIN..]) {
                        *d = left[*a as usize];
                    }
                }
            });
        } else if let Some((o, x, y, ow, oh)) = self.template_darkness() {
            let mut c = canvas(self.comp.w, self.comp.h);
            fill_all(&mut c, [255.0; 3], 1.0, BlendMode::SourceOver);
            draw_rect(&mut c, &o, tf.sk(), x, y, ow, oh, BlendMode::DestinationOut, alpha, FilterQuality::Bicubic);
            full = Plane::of(&c);
        }
        full
    }

    /* ---------- the settings as drawn ---------- */
    /// Title styles and fitted names put into the edits (drawnEdits).
    fn drawn_edits(&self, edits: &Edits, extras: &[Extra]) -> Edits {
        let mut out = edits.clone();
        let fit = edits.text.fit != Some(false);
        let max_w = edits.text.max_w.unwrap_or(1150.0);
        for l in self.layers().iter().filter(|l| l.text().is_some()) {
            let mut e = edits.get(&l.id);
            if fit {
                e.fit_w = Some(max_w);
            }
            if let Some(st) = e.style.clone().filter(|s| s != "template" && !s.is_empty()) {
                e.fx = style_fx(l.text().unwrap().effects.as_ref(), &st);
            }
            out.layers.insert(l.id.clone(), e);
        }
        for x in extras.iter().filter(|x| x.text.is_some()) {
            let mut e = edits.get(&x.def.id);
            e.fx = style_fx(None, x.def.style.as_deref().filter(|s| !s.is_empty()).unwrap_or("white"));
            out.layers.insert(x.def.id.clone(), e);
        }
        out
    }

    fn prepare(&mut self, edits: &Edits) -> (Edits, Vec<Extra>) {
        let extras: Vec<Extra> = edits.extras.iter().map(Extra::new).collect();
        self.follow_mask(edits);
        (self.drawn_edits(edits, &extras), extras)
    }

    /// Brings the kept picture up to these edits: only what changed is drawn.
    pub fn draw(&mut self, edits: &Edits, accent: Option<&str>) {
        let (eff, extras) = self.prepare(edits);
        let acc = accent.filter(|a| !a.is_empty()).map(hex_to_rgb);
        let mut part = self.comp.render(&eff, &self.res, acc, DESIGN, &extras);
        let grade = edits.finish.clone().filter(grades);
        let work = self.comp.frame();
        let (w, h) = (work.width() as usize, work.height() as usize);
        if self.out.is_empty() || grade != self.grade {
            self.out.resize(w * h * 4, 0);
            part = Area::of(work);
        }
        self.grade = grade;
        self.unseen = self.unseen.with(&part);
        if part.is_empty() {
            return;
        }
        let (row, y0, grade) = (w * 4, part.y0 as usize, &self.grade);
        let cols = part.x0 as usize * 4..part.x1 as usize * 4;
        rows(&mut self.out[y0 * row..part.y1 as usize * row], row, |y, d| {
            let y = y0 + y;
            for (o, s) in d.chunks_exact_mut(row).zip(work.data()[y * row..].chunks_exact(row)) {
                o[cols.clone()].copy_from_slice(&s[cols.clone()]);
            }
            if let Some(f) = grade {
                finish_rows(d, (w, h), y, &part, f);
            }
            for o in d.chunks_exact_mut(row) {
                unpremultiply(&mut o[cols.clone()]);
            }
        });
    }
    /// The finished thumbnail (1920x1080 straight RGBA, as exported): put together anew from the layers.
    pub fn render(&mut self, edits: &Edits, accent: Option<&str>) -> Rgba {
        self.comp.forget_frame();
        self.draw(edits, accent);
        Rgba { width: self.comp.w, height: self.comp.h, data: self.out.clone() }
    }
    /// The finished thumbnail for the editor, as last drawn (`draw`): the part that changed since the last call
    /// (everything with `all`) and the whole picture's pixels.
    pub fn view(&mut self, all: bool) -> (Area, &[u8]) {
        let part = std::mem::take(&mut self.unseen);
        (if all { Area { x0: 0, y0: 0, x1: self.comp.w as i32, y1: self.comp.h as i32 } } else { part }, &self.out)
    }

    /// Every layer the editor can show, with its box on the picture (after a render, the boxes are those drawn).
    pub fn layer_info(&mut self, edits: &Edits) -> Vec<LayerInfo> {
        let (eff, extras) = self.prepare(edits);
        let mut out = Vec::new();
        for x in &extras {
            let e = edits.get(&x.def.id);
            let label = match x.def.kind.as_str() {
                "text" => e.text.clone().or(x.def.text.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Text".into()),
                "badge" => format!("Badge: {}", e.text.clone().or(x.def.text.clone()).unwrap_or_default()),
                "icon" => "Champion icon".into(),
                "arrow" => "Arrow".into(),
                "circle" => "Circle".into(),
                k => k.into(),
            };
            out.push(LayerInfo {
                id: x.def.id.clone(),
                kind: if x.text.is_some() { "text".into() } else { "custom".into() },
                name: x.def.kind.clone(),
                label,
                section: Some("Added".into()),
                hidden: e.hidden.unwrap_or(false),
                bounds: self.comp.bounds(Item::Extra(x), &eff, &self.res),
            });
        }
        let bg = self.bg_layer().map(|l| l.id);
        for l in self.layers() {
            let e = edits.get(&l.id);
            let section = if l.text().is_some() {
                Some("Text")
            } else if is_render(&l) {
                Some("Character")
            } else {
                None
            };
            let label = if let Some(t) = l.text() {
                e.text.clone().unwrap_or(t.text.clone())
            } else {
                match &l.kind {
                    Kind::Hue { .. } if l.name.eq_ignore_ascii_case("hue") => "Background hue".into(),
                    Kind::Hue { .. } => "Light colour".into(),
                    Kind::Levels { .. } => "Light brightness".into(),
                    _ if l.name.to_lowercase().contains("lava") => "Light glow".into(),
                    Kind::Pixel(_) if l.name.eq_ignore_ascii_case("bg") => "Backdrop".into(),
                    Kind::Smart(_) if l.name.eq_ignore_ascii_case("bg") => "Background".into(),
                    _ if is_render(&l) => "Character".into(),
                    _ => l.name.clone(),
                }
            };
            let label = if label.is_empty() { l.name.clone() } else { label };
            let placed = !matches!(l.kind, Kind::Group { .. } | Kind::Hue { .. } | Kind::Levels { .. } | Kind::Curves { .. } | Kind::Balance { .. } | Kind::AdjustUnsupported { .. });
            let bounds = if placed { self.comp.bounds(Item::Layer(&l), &eff, &self.res) } else { None };
            let _ = &bg;
            out.push(LayerInfo { id: l.id.clone(), kind: l.kind_name().into(), name: l.name.clone(), label, section: section.map(String::from), hidden: e.hidden.unwrap_or(l.hidden), bounds });
        }
        out.push(LayerInfo {
            id: "__dark".into(),
            kind: "dark".into(),
            name: "Dark shape".into(),
            label: "Shape behind the character".into(),
            section: Some("Shape".into()),
            hidden: edits.dark.as_ref().and_then(|d| d.hidden).unwrap_or(false),
            bounds: None,
        });
        out
    }

    /// The top-most layer at a picture point that moves on the picture: added things, then titles and the
    /// character (thumbnail.js pick). Its id.
    pub fn pick(&mut self, edits: &Edits, x: f64, y: f64) -> Option<String> {
        let (eff, extras) = self.prepare(edits);
        for xt in extras.iter().rev() {
            if edits.get(&xt.def.id).hidden.unwrap_or(false) {
                continue;
            }
            if let Some(b) = self.comp.bounds(Item::Extra(xt), &eff, &self.res) {
                if x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h {
                    return Some(xt.def.id.clone());
                }
            }
        }
        for l in self.layers().iter().rev() {
            if matches!(l.kind, Kind::Group { .. } | Kind::Hue { .. } | Kind::Levels { .. } | Kind::Curves { .. } | Kind::Balance { .. } | Kind::AdjustUnsupported { .. }) {
                continue;
            }
            if edits.get(&l.id).hidden.unwrap_or(l.hidden) || !(l.text().is_some() || is_render(l)) {
                continue;
            }
            if let Some(b) = self.comp.bounds(Item::Layer(l), &eff, &self.res) {
                if x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h {
                    return Some(l.id.clone());
                }
            }
        }
        None
    }

    /// The layer list's previews (thumbnail.js paintThumbs): each listed layer as drawn, its see-through margins
    /// trimmed, fitted into a `tw` x `th` tile (the JS draws 80x48 for its 40x24 rows); the dark shape as the
    /// frame, white where it darkens (also when it is hidden). Needs a render first (the kept pictures are what is
    /// shown). Kept until a layer's picture changes.
    pub fn previews(&mut self, edits: &Edits, tw: u32, th: u32) -> Vec<(String, Rgba)> {
        let ids: Vec<String> = self.layer_info(edits).into_iter().filter(|l| l.section.is_some()).map(|l| l.id).collect();
        let mut out = Vec::new();
        for id in ids {
            let key = match self.comp.unit_of(&id) {
                _ if id == "__dark" => format!("{} {tw} {th}", self.follow_key(&shown_dark(edits))),
                Some(u) => format!("{} {tw} {th}", u.stamp),
                None => String::new(),
            };
            if let Some((_, img)) = self.previews.get(&id).filter(|(k, _)| *k == key) {
                out.push((id, img.clone()));
                continue;
            }
            let tile = if id == "__dark" {
                let full = self.dark_mask(&shown_dark(edits));
                dark_preview(&full, tw, th)
            } else {
                self.comp.unit_of(&id).and_then(|u| layer_preview(&u.canvas, tw, th)).unwrap_or_else(|| canvas(tw, th))
            };
            let img = to_rgba(&tile);
            self.previews.insert(id.clone(), (key, img.clone()));
            out.push((id, img));
        }
        out
    }

    /// The file name the thumbnail is saved under: "TitleCase(sub) TitleCase(title)" (exportPng).
    pub fn export_name(&self, edits: &Edits) -> String {
        let (title, sub) = self.titles();
        let words = |l: &Option<Layer>| l.as_ref().map(|l| edits.get(&l.id).text.unwrap_or(l.text().unwrap().text.clone())).unwrap_or_default();
        [title_case(&words(&sub)), title_case(&words(&title))].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
    }
    /// The edits for a skin seen the first time: the titles say the champion (hero) and the skin (restore()).
    pub fn first_edits(&self, champion: &str, skin: &str) -> serde_json::Value {
        let (title, sub) = self.titles();
        let mut m = serde_json::Map::new();
        if let Some(t) = title {
            let text = if champion.is_empty() { t.text().unwrap().text.clone() } else { champion.to_string() };
            m.insert(t.id.clone(), serde_json::json!({ "text": text }));
        }
        if let Some(s) = sub {
            let text = if skin.is_empty() { s.text().unwrap().text.clone() } else { skin.to_string() };
            m.insert(s.id.clone(), serde_json::json!({ "text": text }));
        }
        serde_json::Value::Object(m)
    }
}

/// The edits with the dark shape not hidden.
fn shown_dark(edits: &Edits) -> Edits {
    let mut e = edits.clone();
    if let Some(d) = &mut e.dark {
        d.hidden = None;
    }
    e
}

/// The dark shape from the mask it makes: white where it darkens, on the frame.
fn dark_preview(mask: &Plane, tw: u32, th: u32) -> Canvas {
    let (w, h, cw, ch) = (mask.w as f64, mask.h as f64, tw as f64, th as f64);
    let k = (cw / w).min(ch / h);
    let (dw, dh) = (w * k, h * k);
    let (x, y) = ((cw - dw) / 2.0, (ch - dh) / 2.0);
    let mut tile = canvas(tw, th);
    let mut p = tiny_skia::Paint::default();
    p.set_color_rgba8(255, 255, 255, 255);
    tile.fill_rect(tiny_skia::Rect::from_xywh(x as f32, y as f32, dw as f32, dh as f32).unwrap(), &p, Transform::identity(), None);
    draw_rect(&mut tile, &mask.black(), Transform::identity(), x, y, dw, dh, BlendMode::DestinationOut, 1.0, FilterQuality::Bicubic);
    tile
}

/// A layer's picture trimmed and fitted into a tile.
fn layer_preview(c: &Canvas, tw: u32, th: u32) -> Option<Canvas> {
    let (bx, by, bw, bh) = opaque_box(c)?;
    // only the box's part of the picture
    let (x0, y0) = (bx.floor() as i32, by.floor() as i32);
    let mut part = canvas((bx + bw).ceil() as u32 - x0 as u32, (by + bh).ceil() as u32 - y0 as u32);
    draw(&mut part, c, -x0, -y0, BlendMode::SourceOver, 1.0);
    let (cw, ch, pad) = (tw as f64, th as f64, 3.0);
    let k = ((cw - pad * 2.0) / bw).min((ch - pad * 2.0) / bh);
    let tf = Transform::from_row(k as f32, 0.0, 0.0, k as f32, ((cw - bw * k) / 2.0 + (x0 as f64 - bx) * k) as f32, ((ch - bh * k) / 2.0 + (y0 as f64 - by) * k) as f32);
    let mut tile = canvas(tw, th);
    draw_tf(&mut tile, &part, tf, BlendMode::SourceOver, 1.0, FilterQuality::Bicubic);
    Some(tile)
}

/// titleCase: lower case, the first letter of each word (after a space or dash) upper.
pub fn title_case(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut out = String::new();
    let mut start = true;
    for c in lower.chars() {
        if start && !c.is_whitespace() {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
        start = c.is_whitespace() || c == '-';
    }
    out.trim().to_string()
}

/// A copy of a small picture with its edge pixels carried on outward by p (padded).
fn padded(src: &Canvas, p: u32) -> Canvas {
    let (w, h) = (src.width(), src.height());
    let (nw, nh) = (w + 2 * p, h + 2 * p);
    let mut c = canvas(nw, nh);
    let s = src.data();
    let d = c.data_mut();
    for y in 0..nh {
        let sy = (y as i64 - p as i64).clamp(0, h as i64 - 1) as u32;
        for x in 0..nw {
            let sx = (x as i64 - p as i64).clamp(0, w as i64 - 1) as u32;
            let si = ((sy * w + sx) * 4) as usize;
            let di = ((y * nw + x) * 4) as usize;
            d[di..di + 4].copy_from_slice(&s[si..si + 4]);
        }
    }
    c
}

/// Where a picture has pixels, the middle 98 % of them (opaqueBox): (x, y, w, h) in its own pixels.
fn opaque_box(src: &Canvas) -> Option<(f64, f64, f64, f64)> {
    let (sw, sh) = (src.width() as f64, src.height() as f64);
    let k = 1f64.min(160.0 / sw).min(90.0 / sh);
    let (w, h) = (((sw * k).round() as u32).max(1), ((sh * k).round() as u32).max(1));
    let mut probe = canvas(w, h);
    draw_tf(&mut probe, src, Transform::from_scale((w as f64 / sw) as f32, (h as f64 / sh) as f32), BlendMode::SourceOver, 1.0, FilterQuality::Bilinear);
    let d = probe.data();
    let mut cols = vec![0f64; w as usize];
    let mut rows = vec![0f64; h as usize];
    let mut total = 0.0;
    for y in 0..h as usize {
        for x in 0..w as usize {
            let a = d[(y * w as usize + x) * 4 + 3] as f64;
            if a > 24.0 {
                cols[x] += a;
                rows[y] += a;
                total += a;
            }
        }
    }
    if total == 0.0 {
        return None;
    }
    let span = |arr: &[f64]| {
        let (mut lo, mut hi) = (0usize, arr.len() - 1);
        let mut acc = 0.0;
        while lo < hi {
            acc += arr[lo];
            if acc >= total * 0.01 {
                break;
            }
            lo += 1;
        }
        acc = 0.0;
        while hi > lo {
            acc += arr[hi];
            if acc >= total * 0.01 {
                break;
            }
            hi -= 1;
        }
        (lo as f64, hi as f64)
    };
    let (x0, x1) = span(&cols);
    let (y0, y1) = span(&rows);
    Some((x0 / k, y0 / k, (x1 - x0 + 1.0) / k, (y1 - y0 + 1.0) / k))
}

/// The strongest colours on the character as accents bright enough for titles (aftereffects.js skinColours):
/// a 24-bin hue histogram of the opaque, coloured pixels (weight s² v), the top 5 distinct bins, each boosted
/// to s .5-.85 and v ≥ .88. The JS samples a 160x200 render. "#rrggbb" list.
pub fn skin_colours(img: &Rgba) -> Vec<String> {
    fn hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
        let mx = r.max(g).max(b);
        let mn = r.min(g).min(b);
        let d = mx - mn;
        let mut h = 0.0;
        if d != 0.0 {
            h = if mx == r { ((g - b) / d) % 6.0 } else if mx == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
        }
        ((h * 60.0 + 360.0) % 360.0, if mx != 0.0 { d / mx } else { 0.0 }, mx / 255.0)
    }
    fn from_hsv(h: f64, s: f64, v: f64) -> [f64; 3] {
        let c = v * s;
        let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
        let m = v - c;
        let (r, g, b) = if h < 60.0 { (c, x, 0.0) } else if h < 120.0 { (x, c, 0.0) } else if h < 180.0 { (0.0, c, x) } else if h < 240.0 { (0.0, x, c) } else if h < 300.0 { (x, 0.0, c) } else { (c, 0.0, x) };
        [(r + m) * 255.0, (g + m) * 255.0, (b + m) * 255.0]
    }
    let mut bins = vec![(0f64, 0f64, 0f64, 0f64); 24];
    for p in img.data.chunks_exact(4) {
        if p[3] < 200 {
            continue;
        }
        let (r, g, b) = (p[0] as f64, p[1] as f64, p[2] as f64);
        let (h, s, v) = hsv(r, g, b);
        if s < 0.25 || v < 0.25 {
            continue;
        }
        let w = s * s * v;
        let bin = &mut bins[((h / 15.0).floor() as usize) % 24];
        bin.0 += w;
        bin.1 += r * w;
        bin.2 += g * w;
        bin.3 += b * w;
    }
    let mut order: Vec<usize> = (0..24).collect();
    // a stable sort by weight, heaviest first (Array.sort is stable)
    order.sort_by(|a, b| bins[*b].0.partial_cmp(&bins[*a].0).unwrap());
    let mut picked: Vec<(usize, String)> = Vec::new();
    for i in order {
        let bin = bins[i];
        if bin.0 <= 0.0 || picked.len() >= 5 {
            break;
        }
        if picked.iter().any(|(j, _)| {
            let d = (*j as i64 - i as i64).abs();
            d.min(24 - d) < 2
        }) {
            continue;
        }
        let (h, s, v) = hsv(bin.1 / bin.0, bin.2 / bin.0, bin.3 / bin.0);
        let c = from_hsv(h, s.clamp(0.5, 0.85), v.max(0.88));
        let hex = format!("#{}", c.iter().map(|v| format!("{:02x}", crate::color::js_round(v.clamp(0.0, 255.0)) as i64)).collect::<String>());
        picked.push((i, hex));
    }
    picked.into_iter().map(|p| p.1).collect()
}
