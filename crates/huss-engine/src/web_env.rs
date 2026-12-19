//! The JavaScript face of the background (env/): maps, studios, moods, placement and the character's light from
//! the scene. See docs/env-api.md for the whole API and how the page uses it.

use crate::env::BackgroundSettings;
use crate::env::moods::{MOODS, STUDIOS};
use crate::web::Engine;
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

fn js(v: Value) -> JsValue {
    serde_wasm_bindgen_like(&v)
}

/// JSON -> JS value without another dependency.
fn serde_wasm_bindgen_like(v: &Value) -> JsValue {
    js_sys::JSON::parse(&v.to_string()).unwrap_or(JsValue::NULL)
}

fn num(v: &Value, k: &str, d: f32) -> f32 {
    v[k].as_f64().map(|x| x as f32).unwrap_or(d)
}

/// settings.video (1.2.7 field names) -> BackgroundSettings.
fn background_settings(v: &Value) -> BackgroundSettings {
    let d = BackgroundSettings::default();
    BackgroundSettings {
        mood: v["mood"].as_str().unwrap_or(&d.mood).to_string(),
        sun: num(v, "sun", d.sun),
        side: num(v, "side", d.side),
        face: num(v, "face", d.face),
        spot_x: num(v, "spotX", d.spot_x),
        spot_z: num(v, "spotZ", d.spot_z),
        turn: num(v, "turn", d.turn),
        bg_blur: num(v, "bgBlur", d.bg_blur),
        vignette: num(v, "vignette", d.vignette),
        blend: num(v, "blend", d.blend),
        scene_light: v["sceneLight"].as_bool().unwrap_or(d.scene_light),
        on: v["background"].as_str() != Some("none") && v["on"].as_bool() != Some(false),
    }
}

fn picture(px: Vec<u8>, w: u32, h: u32) -> JsValue {
    let o = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&o, &"width".into(), &w.into());
    let _ = js_sys::Reflect::set(&o, &"height".into(), &h.into());
    let _ = js_sys::Reflect::set(&o, &"pixels".into(), &js_sys::Uint8Array::from(&px[..]).into());
    o.into()
}

#[wasm_bindgen]
impl Engine {
    /// Puts a map up from `huss_core::scene` bytes (League `load_map`, Deadlock `deadlock_map_scene`). The game is
    /// read from the scene. Returns `{ id, name, game, typicalY, view: { cx, cz, span } | null }`.
    #[wasm_bindgen(js_name = setScene)]
    pub fn set_scene(&mut self, bytes: &[u8]) -> Result<JsValue, JsError> {
        let scene = huss_core::scene::unpack_scene(bytes).map_err(|e| JsError::new(&e))?;
        let mut c = self.cine.borrow_mut();
        let r = if scene.game == "deadlock" {
            let name = scene.id.strip_prefix("deadlock/").unwrap_or(&scene.id).to_string();
            c.backdrop.set_deadlock(&name, &scene, None)
        } else {
            c.backdrop.set_league(&scene)
        };
        r.map_err(|e| JsError::new(&e))?;
        c.invalidate();
        let g = &c.backdrop.ground;
        Ok(js(json!({
            "id": scene.id, "name": scene.name, "game": scene.game, "typicalY": g.typical_y,
            "view": g.view.map(|v| json!({ "cx": v.cx, "cz": v.cz, "span": v.span })),
        })))
    }

    /// The baked light of the Deadlock map that is up (`deadlock_map_light` bytes), or null to light it with the
    /// mood's sun and sky. Call setBackground afterwards so the character's light follows.
    #[wasm_bindgen(js_name = setBakedLight)]
    pub fn set_baked_light(&mut self, bytes: Option<Vec<u8>>) -> Result<(), JsError> {
        let baked = match bytes {
            Some(b) if !b.is_empty() => Some(huss_core::baked::unpack_baked(&b).map_err(|e| JsError::new(&e))?),
            _ => None,
        };
        let mut c = self.cine.borrow_mut();
        c.backdrop.set_baked(baked);
        c.invalidate();
        Ok(())
    }

    /// A studio backdrop ("amber", "sapphire", "select", "occult", "ember", "smoke").
    #[wasm_bindgen(js_name = setStudio)]
    pub fn set_studio(&mut self, key: &str) {
        let mut c = self.cine.borrow_mut();
        c.backdrop.set_studio(key);
        c.invalidate();
    }

    /// Takes the background down (the GPU memory is freed).
    #[wasm_bindgen(js_name = clearScene)]
    pub fn clear_scene(&mut self) {
        let mut c = self.cine.borrow_mut();
        c.backdrop.unload();
        c.env.on = false;
        c.env_light = None;
        c.invalidate();
    }

    /// Applies settings.video (1.2.7 fields: background, mood, sun, side, face, spotX, spotZ, turn, bgBlur, vignette,
    /// blend, sceneLight). Resolves with the ground height under the character once the character's light from the
    /// scene is ready (it renders a small light probe on League maps and studios).
    #[wasm_bindgen(js_name = setBackground)]
    pub fn set_background(&mut self, json_text: &str) -> Result<js_sys::Promise, JsError> {
        let v: Value = serde_json::from_str(json_text).map_err(|e| JsError::new(&format!("background JSON: {e}")))?;
        let bg = background_settings(&v);
        let cine = self.cine.clone();
        Ok(wasm_bindgen_futures::future_to_promise(async move {
            let y = crate::env::jobs::apply_background(&cine, &bg).await;
            Ok(JsValue::from(y))
        }))
    }

    /// `{ id, kind, loaded, gpuBytes, typicalY, view, spot: { x, y, z, turn }, baked: { lightmaps, probes, sky,
    /// reflections, lamps } | null, moon }`
    #[wasm_bindgen(js_name = sceneInfo)]
    pub fn scene_info(&self) -> JsValue {
        let c = self.cine.borrow();
        let b = &c.backdrop;
        let kind = match &b.kind {
            crate::env::Kind::None => "none",
            crate::env::Kind::League(_) => "league",
            crate::env::Kind::Deadlock(_) => "deadlock",
            crate::env::Kind::Studio(_) => "studio",
        };
        let baked = b.baked.as_ref().map(|k| {
            json!({
                "lightmaps": k.lightmapped(), "probes": k.probes.is_some(), "sky": k.sky.is_some(),
                "reflections": k.env.is_some(), "lamps": k.cpu.lights.len(), "moon": k.cpu.moon.is_some(),
            })
        });
        js(json!({
            "id": b.id(), "kind": kind, "loaded": b.loaded(), "gpuBytes": b.gpu_bytes(), "typicalY": b.ground.typical_y,
            "view": b.ground.view.map(|v| json!({ "cx": v.cx, "cz": v.cz, "span": v.span })),
            "spot": { "x": b.spot.x, "y": b.spot.y, "z": b.spot.z, "turn": b.spot.turn },
            "baked": baked, "mood": b.mood.name,
        }))
    }

    /// Height of the ground at a map spot (scene units), or null.
    #[wasm_bindgen(js_name = groundAt)]
    pub fn ground_at(&self, x: f32, z: f32) -> Option<f32> {
        self.cine.borrow().backdrop.ground_at(x, z)
    }

    /// A floor spot near the middle of the map (env.js findSpot): `[x, z]`.
    #[wasm_bindgen(js_name = findSpot)]
    pub fn find_spot(&self) -> Vec<f32> {
        let (x, z) = self.cine.borrow().backdrop.ground.find_spot();
        vec![x, z]
    }

    /// The map spot under a point of the minimap (0..1 across, 0..1 down): `[x, z]` or null.
    #[wasm_bindgen(js_name = spotFromMinimap)]
    pub fn spot_from_minimap(&self, u: f32, v: f32) -> Option<Vec<f32>> {
        self.cine.borrow().backdrop.ground.spot_from_minimap(u, v).map(|(x, z)| vec![x, z])
    }

    /// Where a map spot is on the minimap: `[u, v]` or null.
    #[wasm_bindgen(js_name = minimapFromSpot)]
    pub fn minimap_from_spot(&self, x: f32, z: f32) -> Option<Vec<f32>> {
        self.cine.borrow().backdrop.ground.minimap_from_spot(x, z).map(|(u, v)| vec![u, v])
    }

    /// The map seen from above (size x size; without fog, mood or light, framed on the part you play on). The two
    /// minimap <-> spot calls follow its framing once it resolves. Resolves with `{ width, height, pixels }` (RGBA8, top row first) or
    /// null when no map is up.
    #[wasm_bindgen(js_name = renderMinimap)]
    pub fn render_minimap(&self, size: u32) -> js_sys::Promise {
        let cine = self.cine.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            Ok(match crate::env::topview::minimap(&cine, size).await {
                Some(px) => picture(px, size, size),
                None => JsValue::NULL,
            })
        })
    }

    /// The background alone (the character hidden) at the current camera: `{ width, height, pixels }`, RGBA8 top
    /// row first, straight alpha (the thumbnail editor's map background).
    #[wasm_bindgen(js_name = renderBackground)]
    pub fn render_background(&self, width: u32, height: u32, samples: Option<u32>) -> js_sys::Promise {
        let cine = self.cine.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let shown = {
                let mut c = cine.borrow_mut();
                let v = c.parts_visible();
                c.set_parts_visible(&vec![false; v.len()]);
                c.invalidate();
                v
            };
            let px = crate::jobs::render_still(&cine, width, height, samples.unwrap_or(4), |_| {}).await;
            {
                let mut c = cine.borrow_mut();
                c.set_parts_visible(&shown);
                c.invalidate();
            }
            let px = px.map_err(|e| JsValue::from(JsError::new(&e)))?;
            Ok(picture(px, width, height))
        })
    }

    /// The moods and studios (env.js MOODS / STUDIOS): `{ moods: [name], studios: [{ key, label }] }`.
    #[wasm_bindgen(js_name = backgroundTables)]
    pub fn background_tables() -> JsValue {
        js(json!({
            "moods": MOODS.iter().map(|m| m.name).collect::<Vec<_>>(),
            "studios": STUDIOS.iter().map(|s| json!({ "key": s.key, "label": s.label })).collect::<Vec<_>>(),
        }))
    }
}
