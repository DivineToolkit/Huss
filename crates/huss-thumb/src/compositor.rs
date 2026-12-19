//! The template drawn the way Photoshop composites it (thumbcomp.js Compositor): layers bottom to top with blend
//! modes, masks, clipped layers and adjustments, pass-through groups, adjustments over everything below. Each
//! layer (with what is clipped to it) is drawn once into a kept "unit" until its own settings change; moving a
//! layer only moves its kept picture.
//!
//! The picture is kept too, with the list of what was drawn (`Op`): the next render only draws the part where something
//! is different, all its layers one over the other, rows side by side.

use crate::adjust::{adjust_image, apply_lut, lut_for};
use crate::color::{hex_to_rgb, Shift};
use crate::edits::{Edits, LayerEdit};
use crate::extras::Extra;
use crate::fonts::FontBook;
use crate::model::{Kind, Layer, Model};
use crate::raster::*;
use crate::text::{draw_text, fitted, text_box, Box2, Mat};
use std::collections::HashMap;
use std::sync::Arc;
use tiny_skia::{Paint, Rect};

/// A picture put in place of a layer's own: the character render (frame-sized, drawn as the layer's picture) or a
/// background (cover: fills the frame, centred).
pub struct Replacement {
    pub canvas: Canvas,
    pub cover: bool,
    /// Changes whenever the picture does (part of the kept unit's key).
    pub version: u64,
}

/// What the compositor draws with (thumbcomp.js `res`).
pub struct Resources {
    /// Template pictures by file name.
    pub images: HashMap<String, Canvas>,
    /// Masks (grey in red) as alpha, by file name.
    pub masks: HashMap<String, Canvas>,
    pub fonts: FontBook,
    /// Layer id -> picture in its place.
    pub replace: HashMap<String, Replacement>,
    /// An editor-made mask for one layer (the background's dark shape): (layer id, full-frame mask, key).
    pub made_mask: Option<(String, Plane, String)>,
    /// The champion icon for an added icon (and its version).
    pub icon: Option<(Canvas, u64)>,
}

impl Resources {
    /// A mask picture (grey in red) as an alpha mask (thumbnail.js maskAlpha).
    pub fn mask_alpha_of(grey: &crate::image::Rgba) -> Canvas {
        let mut d = grey.data.clone();
        for p in d.chunks_exact_mut(4) {
            p[3] = p[0];
            p[0] = 255;
            p[1] = 255;
            p[2] = 255;
        }
        let mut c = canvas(grey.width, grey.height);
        put_image_data(&mut c, &d);
        c
    }
    fn made_for(&self, id: &str) -> Option<&(String, Plane, String)> {
        self.made_mask.as_ref().filter(|m| m.0 == id)
    }
    fn key_of(&self, id: &str) -> String {
        self.replace.get(id).map(|r| format!("v{}", r.version)).unwrap_or_default()
    }
}

/// A layer's kept picture: canvas at (ox, oy) before the layer's move; `fixed` when its mask belongs to the frame
/// (then the move is inside the picture).
#[derive(Clone)]
pub struct Unit {
    pub canvas: Canvas,
    pub ox: f64,
    pub oy: f64,
    pub bounds: Option<Box2>,
    pub fixed: bool,
    content: Option<Canvas>,
    sig: String,
    mask_sig: String,
    /// Another number whenever the picture is drawn again.
    pub stamp: u64,
}

/// Where a picture layer sits: its rectangle (a replaced one fills the frame), scaled about its middle.
pub struct PicRect {
    pub img: (f64, f64, f64, f64),
    pub s: f64,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub tx: f64,
    pub ty: f64,
}

pub fn picture_rect(l: &Layer, res: &Resources, e: &LayerEdit, w: f64, h: f64) -> Option<PicRect> {
    let img = if res.replace.contains_key(&l.id) {
        (0.0, 0.0, w, h)
    } else {
        let i = l.picture()?.image.as_ref()?;
        (i.x as f64, i.y as f64, i.w as f64, i.h as f64)
    };
    let s = e.scale.unwrap_or(1.0);
    let (ex, ey) = (e.x.unwrap_or(0.0), e.y.unwrap_or(0.0));
    let cx = img.0 + img.2 / 2.0;
    let cy = img.1 + img.3 / 2.0;
    Some(PicRect { img, s, x: ex + cx - (img.2 / 2.0) * s, y: ey + cy - (img.3 / 2.0) * s, w: img.2 * s, h: img.3 * s, tx: ex + cx - cx * s, ty: ey + cy - cy * s })
}

/// A picture layer drawn over `region` of the frame: placed, mirrored, blurred, its own mask on (thumbcomp.js
/// pictureCanvas).
pub fn picture_canvas(l: &Layer, res: &Resources, e: &LayerEdit, w: f64, h: f64, region: (i64, i64, u32, u32)) -> Canvas {
    let mut c = canvas(region.2, region.3);
    let own = res.replace.get(&l.id);
    let src = match own {
        Some(o) => Some(&o.canvas),
        None => l.picture().and_then(|p| p.image.as_ref()).and_then(|i| res.images.get(&i.file)),
    };
    let r = picture_rect(l, res, e, w, h);
    let (Some(src), Some(r)) = (src, r) else { return c };
    let at = Mat::ID.translate(-region.0 as f64, -region.1 as f64);
    let ex = e.x.unwrap_or(0.0);
    let m = if e.flip == Some(true) {
        Mat([-r.s, 0.0, 0.0, r.s, ex + (r.img.0 + r.img.2 / 2.0) * (1.0 + r.s), r.ty])
    } else {
        Mat([r.s, 0.0, 0.0, r.s, r.tx, r.ty])
    };
    let tf = at.mul(&m).sk();
    let blur_px = e.blur.unwrap_or(0.0);
    let mut layer = if blur_px > 0.05 { canvas(region.2, region.3) } else { std::mem::replace(&mut c, canvas(1, 1)) };
    match own {
        Some(o) if o.cover => {
            let k = (w / o.canvas.width() as f64).max(h / o.canvas.height() as f64);
            let (dw, dh) = (o.canvas.width() as f64 * k, o.canvas.height() as f64 * k);
            draw_rect(&mut layer, &o.canvas, tf, (w - dw) / 2.0, (h - dh) / 2.0, dw, dh, BlendMode::SourceOver, 1.0, FilterQuality::Bilinear);
        }
        _ => draw_rect(&mut layer, src, tf, r.img.0, r.img.1, r.img.2, r.img.3, BlendMode::SourceOver, 1.0, FilterQuality::Bilinear),
    }
    if blur_px > 0.05 {
        blur(&mut layer, blur_px);
        draw(&mut c, &layer, 0, 0, BlendMode::SourceOver, 1.0);
    } else {
        c = layer;
    }
    // the layer's own mask moves with it (not mirrored); outside its rectangle the mask's default
    if let Some(mk) = &l.mask {
        if let Some(ma) = res.masks.get(&mk.file) {
            if e.no_mask != Some(true) && res.made_for(&l.id).is_none() {
                let mut mc = canvas(region.2, region.3);
                let mt = at.mul(&Mat([r.s, 0.0, 0.0, r.s, r.tx, r.ty])).sk();
                if mk.outside >= 128.0 {
                    let mut p = Paint::default();
                    p.set_color_rgba8(255, 255, 255, 255);
                    p.anti_alias = false;
                    mc.fill_rect(Rect::from_xywh(-(w as f32), -(h as f32), (w * 3.0) as f32, (h * 3.0) as f32).unwrap(), &p, mt, None);
                }
                let mut p = Paint::default();
                p.set_color_rgba8(0, 0, 0, 255);
                p.blend_mode = BlendMode::Clear;
                p.anti_alias = true;
                if let Some(rect) = Rect::from_xywh(mk.x as f32, mk.y as f32, mk.w as f32, mk.h as f32) {
                    mc.fill_rect(rect, &p, mt, None);
                }
                draw_rect(&mut mc, ma, mt, mk.x as f64, mk.y as f64, mk.w as f64, mk.h as f64, BlendMode::SourceOver, 1.0, FilterQuality::Bilinear);
                draw(&mut c, &mc, 0, 0, BlendMode::DestinationIn, 1.0);
            }
        }
    }
    c
}

/// A picture's shadow, glow and outline drawn around its shape, under it (thumbcomp.js pictureFx).
pub fn picture_fx(c: Canvas, e: &LayerEdit) -> Canvas {
    let sh = e.shadow.as_ref().filter(|s| s.amount.unwrap_or(0.0) > 0.0);
    let gl = e.glow.as_ref().filter(|g| g.amount.unwrap_or(0.0) > 0.0);
    let ol = e.outline.as_ref().filter(|o| o.size.unwrap_or(0.0) > 0.0);
    if sh.is_none() && gl.is_none() && ol.is_none() {
        return c;
    }
    let mut out = canvas(c.width(), c.height());
    if let Some(sh) = sh {
        let s = soft(&c, sh.size.unwrap_or(30.0).max(0.5) / 2.3, (0.0, sh.drop.unwrap_or(12.0)), None, [0.0; 3], 1.0);
        draw(&mut out, &s, 0, 0, BlendMode::SourceOver, sh.amount.unwrap_or(0.0).min(1.0) as f32);
    }
    if let Some(gl) = gl {
        let col = hex_to_rgb(gl.color.as_deref().filter(|s| !s.is_empty()).unwrap_or("#ffffff"));
        let glow = soft(&c, gl.size.unwrap_or(40.0).max(0.5) / 2.3, (0.0, 0.0), None, col, 1.0);
        // more than 100 % is drawn twice
        let mut k = gl.amount.unwrap_or(0.0);
        while k > 0.0 {
            draw(&mut out, &glow, 0, 0, BlendMode::SourceOver, k.min(1.0) as f32);
            k -= 1.0;
        }
    }
    if let Some(ol) = ol {
        let r = ol.size.unwrap_or(0.0);
        let shape = Plane::of(&c);
        let mut ring = crate::text::stamps(&shape, r, 24, 0.0, 1.0);
        ring.over(&crate::text::stamps(&shape, r, 12, 0.13, 0.5));
        let col = hex_to_rgb(ol.color.as_deref().filter(|s| !s.is_empty()).unwrap_or("#ffffff"));
        draw(&mut out, &ring.tinted(col, 1.0, None), 0, 0, BlendMode::SourceOver, 1.0);
    }
    draw(&mut out, &c, 0, 0, BlendMode::SourceOver, 1.0);
    out
}

/// One adjustment on a canvas through getImageData / putImageData (thumbcomp.js adjust).
fn adjust(c: &mut Canvas, l: &Layer, e: &LayerEdit) {
    edit_image_data(c, |d| adjust_image(d, l, e));
}

/// What is drawn: a template layer or something the editor added.
#[derive(Clone, Copy)]
pub enum Item<'a> {
    Layer(&'a Layer),
    Extra(&'a Extra),
}

impl Item<'_> {
    pub fn id(&self) -> &str {
        match self {
            Item::Layer(l) => &l.id,
            Item::Extra(x) => &x.def.id,
        }
    }
}

pub struct Compositor {
    pub model: Model,
    pub w: u32,
    pub h: u32,
    units: HashMap<String, Unit>,
    stamps: u64,
    /// Colour tables of the adjustments over everything below, by their settings.
    luts: HashMap<String, Arc<Vec<u8>>>,
    /// The picture as last drawn, and what it was drawn from (empty: not drawn yet).
    frame: Canvas,
    ops: Vec<Op>,
}

/// One thing drawn on the picture.
struct Op {
    what: What,
    /// Changes whenever it would come out differently.
    key: String,
    /// The pixels it can change.
    area: Area,
}
enum What {
    /// A kept picture at a place.
    Unit { id: String, x: f64, y: f64, blend: BlendMode, alpha: f32 },
    /// Adjustments over everything below.
    Lut(Arc<Vec<u8>>),
    /// A group on its own canvas.
    Group { ops: Vec<Op>, blend: BlendMode, alpha: f32 },
}

/// Where two lists of drawings can come out differently.
fn changed(old: &[Op], new: &[Op]) -> Area {
    let both = |a: &[Op], b: &[Op]| a.iter().chain(b).fold(Area::default(), |r, o| r.with(&o.area));
    if old.len() == new.len() {
        return old.iter().zip(new).filter(|(a, b)| a.key != b.key).fold(Area::default(), |r, (a, b)| r.with(&a.area).with(&b.area));
    }
    // something shown, hidden, added or removed: what is the same at both ends stays
    let head = old.iter().zip(new).take_while(|(a, b)| a.key == b.key).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a.key == b.key).count();
    both(&old[head..old.len() - tail], &new[head..new.len() - tail])
}

/// Draws `ops` one over the other on some rows (`y0`: the first one), inside `clip`.
fn compose(d: &mut [u8], w: usize, y0: usize, clip: &Area, ops: &[Op], units: &HashMap<String, Unit>) {
    let cols = clip.x0 as usize * 4..clip.x1 as usize * 4;
    for op in ops {
        match &op.what {
            What::Unit { id, x, y, blend, alpha } => {
                if let Some(p) = units.get(id).and_then(|u| Placed::at(&u.canvas, *x, *y, *blend, *alpha)) {
                    p.onto(d, w, y0, clip);
                }
            }
            What::Lut(lut) => {
                for r in d.chunks_exact_mut(w * 4) {
                    let r = &mut r[cols.clone()];
                    unpremultiply(r);
                    apply_lut(r, lut);
                    premultiply(r);
                }
            }
            What::Group { ops, blend, alpha } => {
                let mut g = canvas(w as u32, (d.len() / (w * 4)) as u32);
                compose(g.data_mut(), w, y0, clip, ops, units);
                if let Some(p) = Placed::whole(&g, 0, y0 as i32, *blend, *alpha) {
                    p.onto(d, w, y0, clip);
                }
            }
        }
    }
}

fn sig_of(v: &impl serde::Serialize) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// A kept picture moved by (dx, dy), if any of it is on the picture.
fn unit_op(u: &Unit, id: &str, (dx, dy): (f64, f64), blend: BlendMode, alpha: f32, all: &Area) -> Option<Op> {
    let (x, y) = (u.ox + dx, u.oy + dy);
    let area = Placed::at(&u.canvas, x, y, blend, alpha)?.area.and(all);
    (!area.is_empty()).then(|| Op { key: format!("{id} {} {x} {y} {blend:?} {alpha}", u.stamp), what: What::Unit { id: id.into(), x, y, blend, alpha }, area })
}

impl Compositor {
    pub fn new(model: Model) -> Compositor {
        let (w, h) = (model.width, model.height);
        Compositor { model, w, h, units: HashMap::new(), stamps: 0, luts: HashMap::new(), frame: canvas(w, h), ops: Vec::new() }
    }
    /// Forget a layer's kept picture (its source changed), or all of them.
    pub fn invalidate(&mut self, id: Option<&str>) {
        match id {
            Some(id) => {
                self.units.remove(id);
            }
            None => self.units.clear(),
        }
    }
    /// Draw the whole picture next time.
    pub fn forget_frame(&mut self) {
        self.ops.clear();
    }
    /// The picture as last drawn.
    pub fn frame(&self) -> &Canvas {
        &self.frame
    }
    pub fn unit_of(&self, id: &str) -> Option<&Unit> {
        self.units.get(id)
    }

    /// The layer's kept picture, drawn again only when its settings changed. Returned by reference: a clone
    /// would copy a frame-sized canvas for every layer on every render.
    fn unit(&mut self, item: Item, clipped: &[&Layer], edits: &Edits, res: &Resources, shift: &Shift, accent_key: &str) -> &Unit {
        let id = item.id().to_string();
        let e = edits.get(&id);
        let made = res.made_for(&id);
        let fixed = made.is_some();
        let mut e0 = e.clone();
        if !fixed {
            e0.x = Some(0.0);
            e0.y = Some(0.0);
        }
        let uses_accent = match item {
            Item::Layer(l) => l.text().is_some_and(|t| t.effects.is_some()) || e0.fx.is_some(),
            Item::Extra(_) => true,
        };
        let key_of = match item {
            Item::Layer(l) => res.key_of(&l.id),
            Item::Extra(x) => x.key(res),
        };
        let sig = sig_of(&(
            &e0,
            clipped.iter().map(|c| edits.get(&c.id)).collect::<Vec<_>>(),
            if uses_accent { accent_key } else { "" },
            key_of,
        ));
        let mask_sig = made.map(|m| m.2.clone()).unwrap_or_default();
        let hit = self.units.get(&id).map(|o| (o.sig == sig, o.mask_sig == mask_sig));
        if hit == Some((true, true)) {
            return &self.units[&id];
        }
        self.stamps += 1;
        let stamp = self.stamps;
        // the colour work is kept apart from the made mask: moving the character only puts a new mask on
        if hit.is_some_and(|h| h.0) {
            let u = self.units.get_mut(&id).unwrap();
            if let (Some(content), Some(m)) = (&u.content, made) {
                with_mask(content, &m.1, &mut u.canvas);
                u.mask_sig = mask_sig;
                u.stamp = stamp;
                return &self.units[&id];
            }
        }
        let (w, h) = (self.w as f64, self.h as f64);
        let mut u = match item {
            Item::Layer(l) if l.text().is_some() => {
                let t = l.text().unwrap();
                let font = res.fonts.get_or_fallback(e0.font.as_deref().or(t.font.as_deref()));
                match font {
                    Some(f) => {
                        let et = fitted(t, &e0, &f);
                        let sh = if t.effects.is_some() || e0.fx.is_some() { *shift } else { Shift::none() };
                        let d = draw_text(t, &et, &f, &sh);
                        Unit { canvas: d.canvas, ox: d.x, oy: d.y, bounds: Some(d.bounds), fixed, content: None, sig: String::new(), mask_sig: String::new(), stamp }
                    }
                    None => Unit { canvas: canvas(1, 1), ox: 0.0, oy: 0.0, bounds: None, fixed, content: None, sig: String::new(), mask_sig: String::new(), stamp },
                }
            }
            Item::Extra(x) => {
                let d = x.draw(&e0, shift, res);
                Unit { canvas: d.canvas, ox: d.x, oy: d.y, bounds: Some(d.bounds), fixed, content: None, sig: String::new(), mask_sig: String::new(), stamp }
            }
            Item::Layer(l) => {
                // drawn over the picture's whole scaled area (plus room for its glow and outline), not just the frame
                let r = picture_rect(l, res, &e0, w, h);
                let pad = {
                    let o = e0.outline.as_ref().and_then(|o| o.size).unwrap_or(0.0);
                    let g = e0.glow.as_ref().filter(|g| g.amount.unwrap_or(0.0) > 0.0).map(|g| g.size.unwrap_or(40.0) * 1.4).unwrap_or(0.0);
                    let s = e0.shadow.as_ref().filter(|s| s.amount.unwrap_or(0.0) > 0.0).map(|s| s.size.unwrap_or(30.0) * 1.4 + s.drop.unwrap_or(0.0)).unwrap_or(0.0);
                    o.max(g).max(s).ceil()
                };
                let mut region = (0i64, 0i64, self.w, self.h);
                if let (false, Some(r)) = (fixed, &r) {
                    let x0 = (-w).max((r.x - pad).floor());
                    let y0 = (-h).max((r.y - pad).floor());
                    let x1 = (2.0 * w).min((r.x + r.w + pad).ceil());
                    let y1 = (2.0 * h).min((r.y + r.h + pad).ceil());
                    if x1 > x0 && y1 > y0 {
                        region = (x0 as i64, y0 as i64, (x1 - x0) as u32, (y1 - y0) as u32);
                    }
                }
                let c = picture_canvas(l, res, &e0, w, h, region);
                Unit { canvas: c, ox: region.0 as f64, oy: region.1 as f64, bounds: r.map(|r| Box2 { x: r.x, y: r.y, w: r.w, h: r.h }), fixed, content: None, sig: String::new(), mask_sig: String::new(), stamp }
            }
        };
        for c in clipped {
            let ce = edits.get(&c.id);
            if ce.hidden.unwrap_or(c.hidden) {
                continue;
            }
            if c.is_adjustment() {
                adjust(&mut u.canvas, c, &ce);
                continue;
            }
            if matches!(c.kind, Kind::AdjustUnsupported { .. } | Kind::Group { .. }) {
                continue;
            }
            let (cc, cx, cy): (Canvas, f64, f64) = if let Some(t) = c.text() {
                match res.fonts.get_or_fallback(t.font.as_deref()) {
                    Some(f) => {
                        let d = draw_text(t, &ce, &f, &Shift::none());
                        (d.canvas, d.x, d.y)
                    }
                    None => continue,
                }
            } else {
                (picture_canvas(c, res, &ce, w, h, (0, 0, self.w, self.h)), 0.0, 0.0)
            };
            let a = ce.opacity.unwrap_or(c.opacity) as f32;
            draw_at(&mut u.canvas, &cc, cx - u.ox, cy - u.oy, BlendMode::SourceAtop, a);
        }
        if let Item::Layer(l) = item {
            if l.text().is_none() {
                u.canvas = picture_fx(u.canvas, &e0);
            }
        }
        if let Some(m) = made {
            // the unmasked picture is kept for a later mask-only change
            let mut masked = canvas(u.canvas.width(), u.canvas.height());
            with_mask(&u.canvas, &m.1, &mut masked);
            u.content = Some(std::mem::replace(&mut u.canvas, masked));
        }
        u.sig = sig;
        u.mask_sig = mask_sig;
        u.fixed = fixed;
        self.units.insert(id.clone(), u);
        &self.units[&id]
    }

    /// The whole picture (thumbcomp.js render): template layers, then the added things on top. The part that is not as
    /// it was before (see `frame`).
    pub fn render(&mut self, edits: &Edits, res: &Resources, accent: Option<[f64; 3]>, design: [f64; 3], extras: &[Extra]) -> Area {
        let shift = Shift::new(design, accent);
        let key = accent.map(|a| format!("{},{},{}", crate::color::js_num(a[0]), crate::color::js_num(a[1]), crate::color::js_num(a[2]))).unwrap_or_default();
        let all = Area::of(&self.frame);
        let mut ops = Vec::new();
        let layers = std::mem::take(&mut self.model.layers);
        self.list(&mut ops, &layers, edits, res, &shift, &key);
        self.model.layers = layers;
        for x in extras {
            let e = edits.get(&x.def.id);
            if e.hidden.unwrap_or(false) {
                continue;
            }
            let u = self.unit(Item::Extra(x), &[], edits, res, &shift, &key);
            ops.extend(unit_op(u, &x.def.id, (e.x.unwrap_or(0.0), e.y.unwrap_or(0.0)), BlendMode::SourceOver, e.opacity.unwrap_or(1.0) as f32, &all));
        }
        let part = if self.ops.is_empty() { all } else { changed(&self.ops, &ops).and(&all) };
        self.ops = ops;
        let (ops, units, w) = (&self.ops, &self.units, self.w as usize);
        rows_of(&mut self.frame, part, |y, d| {
            for r in d.chunks_exact_mut(w * 4) {
                r[part.x0 as usize * 4..part.x1 as usize * 4].fill(0);
            }
            compose(d, w, y, &part, ops, units);
        });
        part
    }

    fn list(&mut self, ops: &mut Vec<Op>, list: &[Layer], edits: &Edits, res: &Resources, shift: &Shift, key: &str) {
        let all = Area::of(&self.frame);
        let mut i = 0;
        while i < list.len() {
            let l = &list[i];
            let e = edits.get(&l.id);
            let mut clipped: Vec<&Layer> = Vec::new();
            while i + 1 < list.len() && list[i + 1].clip {
                i += 1;
                clipped.push(&list[i]);
            }
            i += 1;
            if e.hidden.unwrap_or(l.hidden) {
                continue;
            }
            let opacity = e.opacity.unwrap_or(l.opacity);
            if let Kind::Group { children } = &l.kind {
                if opacity >= 0.999 && l.blend == "pass through" {
                    self.list(ops, children, edits, res, shift, key);
                    continue;
                }
                let mut inner = Vec::new();
                self.list(&mut inner, children, edits, res, shift, key);
                let (blend, alpha) = (blend_of(Some(&l.blend)), opacity as f32);
                let key = format!("{blend:?} {alpha} [{}]", inner.iter().map(|o| o.key.as_str()).collect::<Vec<_>>().join(","));
                ops.push(Op { what: What::Group { ops: inner, blend, alpha }, key, area: all });
                continue;
            }
            if l.is_adjustment() {
                // not clipped: changes all below; adjustments that follow one another go together as one colour table.
                // (The clipped layers gathered above can only follow a non-adjustment; an adjustment run is not
                // interrupted by them in the JS either, since a clip layer after an adjustment was taken as clipped.)
                let mut run: Vec<(&Layer, LayerEdit)> = vec![(l, e.clone())];
                let mut j = i;
                // the JS consumed clipped layers into `clipped` first; it then extends the run from there
                while j < list.len() && list[j].is_adjustment() && !list[j].clip {
                    let n = &list[j];
                    let ne = edits.get(&n.id);
                    if !ne.hidden.unwrap_or(n.hidden) {
                        run.push((n, ne));
                    }
                    j += 1;
                }
                i = j;
                let key = sig_of(&run.iter().map(|(a, e)| (&a.id, e)).collect::<Vec<_>>());
                if self.luts.len() > 16 {
                    self.luts.clear();
                }
                let lut = self.luts.entry(key.clone()).or_insert_with(|| Arc::new(lut_for(&run))).clone();
                ops.push(Op { what: What::Lut(lut), key, area: all });
                continue;
            }
            if matches!(l.kind, Kind::AdjustUnsupported { .. }) {
                continue;
            }
            let u = self.unit(Item::Layer(l), &clipped, edits, res, shift, key);
            let by = if u.fixed { (0.0, 0.0) } else { (e.x.unwrap_or(0.0), e.y.unwrap_or(0.0)) };
            ops.extend(unit_op(u, &l.id, by, blend_of(Some(&l.blend)), opacity as f32, &all));
        }
    }

    /// Where a layer is on the picture (for picking it and outlining it) (thumbcomp.js bounds).
    pub fn bounds(&self, item: Item, edits: &Edits, res: &Resources) -> Option<Box2> {
        let id = item.id();
        let e = edits.get(id);
        let u = self.units.get(id);
        let mut b = u.and_then(|u| u.bounds);
        if b.is_none() {
            let mut e0 = e.clone();
            e0.x = Some(0.0);
            e0.y = Some(0.0);
            b = match item {
                Item::Layer(l) => match l.text() {
                    Some(t) => {
                        let f = res.fonts.get_or_fallback(e0.font.as_deref().or(t.font.as_deref()))?;
                        Some(text_box(t, &fitted(t, &e0, &f), &f))
                    }
                    None => picture_rect(l, res, &e0, self.w as f64, self.h as f64).map(|r| Box2 { x: r.x, y: r.y, w: r.w, h: r.h }),
                },
                Item::Extra(_) => None,
            };
        }
        let b = b?;
        let fixed = u.is_some_and(|u| u.fixed);
        Some(Box2 { x: b.x + if fixed { 0.0 } else { e.x.unwrap_or(0.0) }, y: b.y + if fixed { 0.0 } else { e.y.unwrap_or(0.0) }, w: b.w, h: b.h })
    }
}
