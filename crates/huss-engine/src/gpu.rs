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
        wgpu::Features::FLOAT32_BLENDABLE
            | wgpu::Features::FLOAT32_FILTERABLE
            | wgpu::Features::TEXTURE_COMPRESSION_BC
    }

    pub fn from(f: wgpu::Features) -> Self {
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
}

impl Gpu {
    pub async fn new(
        instance: wgpu::Instance,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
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
        // The shaders write sRGB themselves (like 1.2.7), so present to a non-sRGB format.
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
        Ok(Self {
            caps: Caps::from(device.features()),
            adapter_name: adapter.get_info().name,
            device,
            queue,
            surface,
            config,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 || (width == self.config.width && height == self.config.height)
        {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    /// The next window image to draw into; None when the window is hidden or the surface was just rebuilt.
    pub fn frame(&mut self) -> Result<Option<wgpu::SurfaceTexture>, String> {
        use wgpu::CurrentSurfaceTexture as Cst;
        match self.surface.get_current_texture() {
            Cst::Success(f) | Cst::Suboptimal(f) => Ok(Some(f)),
            Cst::Timeout | Cst::Occluded => Ok(None),
            Cst::Outdated | Cst::Lost => {
                self.surface.configure(&self.device, &self.config);
                Ok(None)
            }
            #[allow(unreachable_patterns)]
            other => Err(format!("surface: {other:?}")),
        }
    }
}
