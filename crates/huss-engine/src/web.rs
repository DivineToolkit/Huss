//! The JavaScript face of the engine, used by the page.

use crate::gpu::Gpu;
use crate::viewport::Viewport;
use huss_core::model::Model;
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
}

#[wasm_bindgen]
pub struct Engine {
    gpu: Gpu,
    view: Viewport,
    model: Option<Model>,
}

fn set(o: &js_sys::Object, k: &str, v: JsValue) {
    let _ = js_sys::Reflect::set(o, &k.into(), &v);
}

#[wasm_bindgen]
impl Engine {
    /// Starts WebGPU on `canvas`. Rejects with a readable message if WebGPU is missing.
    pub async fn create(canvas: HtmlCanvasElement) -> Result<Engine, JsError> {
        let (w, h) = (canvas.width(), canvas.height());
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas)).map_err(|e| JsError::new(&format!("WebGPU surface: {e}")))?;
        let gpu = Gpu::new(instance, surface, w, h).await.map_err(|e| JsError::new(&e))?;
        let view = Viewport::new(&gpu);
        Ok(Engine { gpu, view, model: None })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.gpu.resize(width, height);
    }

    pub fn render(&mut self) -> Result<(), JsError> {
        self.view.render(&mut self.gpu).map_err(|e| JsError::new(&e))
    }

    /// Takes a packed model from the backend's `load_model`. Returns `{ name, vertices, triangles, bones, parts: [{ name, visible, effect }] }`.
    #[wasm_bindgen(js_name = setModel)]
    pub fn set_model(&mut self, data: &[u8]) -> Result<JsValue, JsError> {
        let m = huss_core::pack::unpack(data).map_err(|e| JsError::new(&e))?;
        self.view.set_model(&self.gpu, &m);
        let o = js_sys::Object::new();
        set(&o, "name", m.name.clone().into());
        set(&o, "vertices", (m.positions.len() as u32).into());
        set(&o, "triangles", ((m.indices.len() / 3) as u32).into());
        set(&o, "bones", (m.bones.len() as u32).into());
        let parts = js_sys::Array::new();
        for p in &m.parts {
            let po = js_sys::Object::new();
            set(&po, "name", p.name.clone().into());
            set(&po, "visible", p.visible.into());
            set(&po, "effect", p.is_effect.into());
            parts.push(&po);
        }
        set(&o, "parts", parts.into());
        self.model = Some(m);
        Ok(o.into())
    }

    /// Drag on the view: dx, dy in fractions of the view height.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.view.camera.rotate(dx * std::f32::consts::PI, dy * std::f32::consts::PI);
    }

    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.view.camera.pan(dx, dy);
    }

    pub fn zoom(&mut self, factor: f32) {
        self.view.camera.zoom(factor);
    }

    #[wasm_bindgen(js_name = resetCamera)]
    pub fn reset_camera(&mut self) {
        self.view.reset_camera();
    }

    #[wasm_bindgen(js_name = setPartVisible)]
    pub fn set_part_visible(&mut self, part: usize, visible: bool) {
        self.view.set_part_visible(part, visible);
    }

    #[wasm_bindgen(js_name = setDoubleSided)]
    pub fn set_double_sided(&mut self, on: bool) {
        if let Some(m) = &self.model {
            self.view.set_double_sided(on, m);
        }
    }

    /// `{ adapter, float32Blendable, float32Filterable, bc }`
    pub fn info(&self) -> JsValue {
        let o = js_sys::Object::new();
        set(&o, "adapter", self.gpu.adapter_name.clone().into());
        set(&o, "float32Blendable", self.gpu.caps.float32_blendable.into());
        set(&o, "float32Filterable", self.gpu.caps.float32_filterable.into());
        set(&o, "bc", self.gpu.caps.bc.into());
        o.into()
    }
}
