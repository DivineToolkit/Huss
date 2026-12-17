//! The JavaScript face of the engine, used by the page.

use crate::gpu::Gpu;
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
}

#[wasm_bindgen]
pub struct Engine {
    gpu: Gpu,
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
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
            .map_err(|e| JsError::new(&format!("WebGPU surface: {e}")))?;
        let gpu = Gpu::new(instance, surface, w, h).await.map_err(|e| JsError::new(&e))?;
        Ok(Engine { gpu })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.gpu.resize(width, height);
    }

    pub fn render(&mut self) -> Result<(), JsError> {
        self.gpu.render_test().map_err(|e| JsError::new(&e))
    }

    /// `{ adapter, float32Blendable, float32Filterable, bc }`
    pub fn info(&self) -> JsValue {
        let o = js_sys::Object::new();
        let set = |k: &str, v: JsValue| {
            let _ = js_sys::Reflect::set(&o, &k.into(), &v);
        };
        set("adapter", self.gpu.adapter_name.clone().into());
        set("float32Blendable", self.gpu.caps.float32_blendable.into());
        set("float32Filterable", self.gpu.caps.float32_filterable.into());
        set("bc", self.gpu.caps.bc.into());
        o.into()
    }
}
