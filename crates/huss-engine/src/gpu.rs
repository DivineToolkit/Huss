//! GPU device, surface and the features the renderer depends on.

/// Optional GPU features Huss uses, each with a fallback.
#[derive(Debug, Clone, Copy, Default)]
pub struct Caps {
    /// Additive blending into Rgba32Float (progressive accumulation). Fallback: Rgba16Float.
    pub float32_blendable: bool,
    /// Filtering Rgba32Float textures. Fallback: nearest sampling.
    pub float32_filterable: bool,
    /// BC1-BC3 compressed textures (League map textures). Fallback: CPU decode to RGBA8.
    pub bc: bool,
}

impl Caps {
    pub fn wanted() -> wgpu::Features {
        wgpu::Features::FLOAT32_BLENDABLE | wgpu::Features::FLOAT32_FILTERABLE | wgpu::Features::TEXTURE_COMPRESSION_BC
    }

    fn from(f: wgpu::Features) -> Self {
        Self {
            float32_blendable: f.contains(wgpu::Features::FLOAT32_BLENDABLE),
            float32_filterable: f.contains(wgpu::Features::FLOAT32_FILTERABLE),
            bc: f.contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
        }
    }
}

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub surface: wgpu::Surface<'static>,
    pub config: wgpu::SurfaceConfiguration,
    pub caps: Caps,
    pub adapter_name: String,
    test: wgpu::RenderPipeline,
}

impl Gpu {
    pub async fn new(instance: wgpu::Instance, surface: wgpu::Surface<'static>, width: u32, height: u32) -> Result<Self, String> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|e| format!("No GPU adapter: {e}"))?;

        let features = adapter.features() & Caps::wanted();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("huss"),
                required_features: features,
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .map_err(|e| format!("GPU device: {e}"))?;

        let surface_caps = surface.get_capabilities(&adapter);
        // Post-processing writes sRGB itself (like 1.2.7), so present to a non-sRGB format.
        let format = surface_caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.has_srgb_suffix())
            .unwrap_or(surface_caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: surface_caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let test = test_pipeline(&device, format);
        Ok(Self {
            caps: Caps::from(device.features()),
            adapter_name: adapter.get_info().name,
            device,
            queue,
            surface,
            config,
            test,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 || (width == self.config.width && height == self.config.height) {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    /// M0 test frame: the app background with a gradient triangle.
    pub fn render_test(&mut self) -> Result<(), String> {
        use wgpu::CurrentSurfaceTexture as Cst;
        let frame = match self.surface.get_current_texture() {
            Cst::Success(f) | Cst::Suboptimal(f) => f,
            // Hidden or minimised: skip this frame.
            Cst::Timeout | Cst::Occluded => return Ok(()),
            Cst::Outdated | Cst::Lost => {
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            #[allow(unreachable_patterns)]
            other => return Err(format!("surface: {other:?}")),
        };
        let view = frame.texture.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("test"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        // #0b0912, the 1.2.7 window background.
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.043, g: 0.035, b: 0.071, a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.test);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
        self.queue.present(frame);
        Ok(())
    }
}

fn test_pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("test"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/test.wgsl").into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("test"),
        layout: None,
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            targets: &[Some(format.into())],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}
