use std::time::Duration;

use wgpu::{CurrentSurfaceTexture, Instance, Surface, SurfaceTarget, TextureFormat};

/// Why something could not be drawn.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// No usable graphics adapter.
    #[error("no usable graphics adapter")]
    Adapter(#[source] wgpu::RequestAdapterError),
    /// The adapter refused to open a device.
    #[error("the graphics device could not be opened")]
    Device(#[source] wgpu::RequestDeviceError),
    /// The window cannot be drawn into.
    #[error("the window cannot be drawn into: {0}")]
    Surface(String),
    /// Pixels could not be copied back from the GPU.
    #[error("the picture could not be read back: {0}")]
    Readback(String),
    /// The file for a picture could not be created.
    #[error("the picture file could not be created")]
    File(#[source] std::io::Error),
    /// The picture could not be stored.
    #[error("the picture could not be written")]
    Encode(#[from] png::EncodingError),
}

/// Open graphics device.
#[derive(Debug)]
pub struct Gpu {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    adapter: wgpu::Adapter,
}

/// The drawable part of a window.
#[derive(Debug)]
pub struct WindowSurface {
    surface: Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    #[cfg(windows)]
    room: Option<crate::room::Room>,
}

/// Connects to the graphics of the system.
fn new_instance() -> Instance {
    #[cfg_attr(not(windows), expect(unused_mut, reason = "changed only on Windows"))]
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    // Direct3D is what Windows and its drivers are made for; Vulkan comes first otherwise, and the Vulkan drivers of
    // some graphics cards crash. `WGPU_BACKEND` still picks another one.
    #[cfg(windows)]
    {
        descriptor.backends = wgpu::Backends::DX12;
    }
    let mut descriptor = descriptor.with_env();
    // `WindowSurface::is_ready` waits; wgpu would block the thread of the window for up to a second.
    descriptor.backend_options.dx12.latency_waitable_object = wgpu::Dx12UseFrameLatencyWaitableObject::DontWait;
    Instance::new(descriptor)
}

impl Gpu {
    async fn open(instance: &Instance, surface: Option<&Surface<'_>>) -> Result<Self, Error> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: false,
                compatible_surface: surface,
                apply_limit_buckets: false,
            })
            .await
            .map_err(Error::Adapter)?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("wui device"),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                ..wgpu::DeviceDescriptor::default()
            })
            .await
            .map_err(Error::Device)?;
        Ok(Self { device, queue, adapter })
    }

    /// Opens the GPU for drawing into a window of the given physical size, and waits for it.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when no device can present to the window.
    #[cfg(not(target_family = "wasm"))]
    pub fn for_window(
        target: impl Into<SurfaceTarget<'static>>,
        width: u32,
        height: u32,
    ) -> Result<(Self, WindowSurface), Error> {
        pollster::block_on(Self::open_window(target, width, height))
    }

    /// Opens the GPU for drawing into a window or canvas of the given physical size.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when no device can present to the window.
    pub async fn open_window(
        target: impl Into<SurfaceTarget<'static>>,
        width: u32,
        height: u32,
    ) -> Result<(Self, WindowSurface), Error> {
        let instance = new_instance();
        let surface = instance
            .create_surface(target)
            .map_err(|error| Error::Surface(error.to_string()))?;
        let gpu = Self::open(&instance, Some(&surface)).await?;
        let mut config = surface
            .get_default_config(&gpu.adapter, width.max(1), height.max(1))
            .ok_or_else(|| Error::Surface("the adapter does not support it".to_owned()))?;
        // Blend in gamma space like browsers and CoreText do, so colors in the theme look as written.
        let formats = surface.get_capabilities(&gpu.adapter).formats;
        if let Some(format) = formats
            .into_iter()
            .find(|format| matches!(format, TextureFormat::Bgra8Unorm | TextureFormat::Rgba8Unorm))
        {
            config.format = format;
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        config.desired_maximum_frame_latency = 1;
        surface.configure(&gpu.device, &config);
        let surface = WindowSurface {
            surface,
            config,
            #[cfg(windows)]
            room: None,
        };
        Ok((gpu, surface))
    }

    /// Opens the GPU without a window.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when there is no usable device.
    #[cfg(not(target_family = "wasm"))]
    pub fn headless() -> Result<Self, Error> {
        let instance = new_instance();
        pollster::block_on(Self::open(&instance, None))
    }

    /// Name of the graphics adapter.
    pub fn adapter_name(&self) -> String {
        self.adapter.get_info().name
    }

    /// Blocks until all submitted work is finished; for measurements.
    pub fn wait(&self) {
        if let Err(error) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            tracing::warn!(%error, "waiting for the GPU failed");
        }
    }
}

impl WindowSurface {
    /// Pixel format to create the [`Renderer`](crate::Renderer) with.
    pub fn format(&self) -> TextureFormat {
        self.config.format
    }

    /// Size in physical pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// Adapts to a new physical size of the window.
    pub fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        let size = (width.max(1), height.max(1));
        if size != self.size() {
            (self.config.width, self.config.height) = size;
            self.surface.configure(&gpu.device, &self.config);
        }
    }

    /// Sets what is called, on another thread, when [`is_ready`](Self::is_ready) is worth asking again.
    #[cfg_attr(
        not(windows),
        expect(unused_variables, clippy::unused_self, reason = "other systems are always ready")
    )]
    pub fn set_waker(&mut self, wake: impl Fn() + Send + 'static) {
        #[cfg(windows)]
        {
            self.room = crate::room::Room::watch(wake)
                .inspect_err(|error| tracing::warn!(%error, "the window waits for the display itself"))
                .ok();
        }
    }

    /// Whether the system has room for another frame. Waits for that at most as long as told; when the answer is no,
    /// the [waker](Self::set_waker) is called later. A frame drawn without room may block the thread of the window
    /// until a busy GPU gets to it.
    #[cfg_attr(
        not(windows),
        expect(unused_variables, clippy::unused_self, reason = "other systems are always ready")
    )]
    pub fn is_ready(&self, patience: Duration) -> bool {
        #[cfg(windows)]
        if let Some(room) = &self.room {
            return room.is_free(&self.surface, patience);
        }
        true
    }

    /// The next frame to draw into, or `None` when the window cannot show one now.
    pub(crate) fn acquire(&self, gpu: &Gpu) -> Option<wgpu::SurfaceTexture> {
        for _ in 0..2 {
            match self.surface.get_current_texture() {
                CurrentSurfaceTexture::Success(texture) | CurrentSurfaceTexture::Suboptimal(texture) => {
                    #[cfg(windows)]
                    if let Some(room) = &self.room {
                        room.fill();
                    }
                    return Some(texture);
                }
                CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
                    self.surface.configure(&gpu.device, &self.config);
                }
                CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => return None,
                CurrentSurfaceTexture::Validation => {
                    tracing::error!("the window surface is not usable");
                    return None;
                }
            }
        }
        None
    }
}
