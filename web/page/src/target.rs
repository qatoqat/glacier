//! The canvas as the renderer's target, supersampled like the desktop's window (src/surface.rs).

use crate::gpu::Timer;
use crate::lanczos::{Lanczos, Supersample};
use ruffle_render::backend::RenderBackend;
use ruffle_render_wgpu::backend::{WgpuRenderBackend, create_wgpu_instance, request_adapter_and_device};
use ruffle_render_wgpu::descriptors::Descriptors;
use ruffle_render_wgpu::target::{RenderTarget, RenderTargetFrame};
use std::cell::{Cell, RefCell};
use std::error::Error;
use std::rc::Rc;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use web_sys::HtmlCanvasElement;

/// What a renderer runs on.
pub struct On {
    pub name: &'static str,
    /// Whether it can supersample (drawing into float textures is an extension of WebGL).
    pub supersamples: bool,
}

/// A renderer on a new canvas, and what it runs on.
pub async fn renderer(
    webgpu: bool,
    supersample: Rc<Cell<Supersample>>,
    gpu: Rc<RefCell<Option<Timer>>>,
) -> Result<(Box<dyn RenderBackend>, HtmlCanvasElement, On), Box<dyn Error>> {
    let document = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
    let canvas = document.create_element("canvas").map_err(|_| "no canvas")?;
    let canvas: HtmlCanvasElement = canvas.dyn_into().map_err(|_| "no canvas")?;
    let backends = if webgpu { wgpu::Backends::BROWSER_WEBGPU } else { wgpu::Backends::GL };
    // As `WgpuRenderBackend::for_canvas` does.
    let gl = wgpu::GlBackendOptions { fence_behavior: wgpu::GlFenceBehavior::AutoFinish, ..Default::default() };
    let instance = create_wgpu_instance(backends, wgpu::BackendOptions { gl, ..Default::default() }, None);
    let surface = instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))?;
    let power = wgpu::PowerPreference::HighPerformance;
    let (adapter, device, queue) = request_adapter_and_device(backends, &instance, Some(&surface), power).await?;
    let descriptors = Descriptors::new(instance, adapter, device, queue);
    let float = descriptors.adapter.get_texture_format_features(wgpu::TextureFormat::Rgba16Float);
    let supersamples = float.allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT);
    if !supersamples {
        supersample.set(Supersample::OFF);
    }
    let target = CanvasTarget::new(surface, &descriptors, supersample, gpu);
    let renderer = WgpuRenderBackend::new(Arc::new(descriptors), target)?;
    let name = if webgpu { "WebGPU in the browser" } else { "WebGL 2 in the browser" };
    Ok((Box::new(renderer), canvas, On { name, supersamples }))
}

#[derive(Debug)]
struct CanvasTarget {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    supersample: Rc<Cell<Supersample>>,
    lanczos: Option<(Lanczos, Supersample)>,
    /// Times the frames drawn (not those left out, which that would cost), if there is one.
    gpu: Rc<RefCell<Option<Timer>>>,
    /// Changes with the supersampled frame texture (see `persistent_frame`).
    epoch: u64,
}

impl CanvasTarget {
    fn new(surface: wgpu::Surface<'static>, descriptors: &Descriptors, supersample: Rc<Cell<Supersample>>, gpu: Rc<RefCell<Option<Timer>>>) -> Self {
        // Flash blends in sRGB space, so like Ruffle prefer a non-sRGB format (or view one as such).
        let capabilities = surface.get_capabilities(&descriptors.adapter);
        let linear = |f: &&wgpu::TextureFormat| matches!(f, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm);
        let format = capabilities.formats.iter().find(linear).or_else(|| capabilities.formats.first()).copied();
        let format = format.unwrap_or(wgpu::TextureFormat::Rgba8Unorm);
        let linear = format.remove_srgb_suffix();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: 1,
            height: 1,
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: capabilities.alpha_modes[0],
            view_formats: if linear == format { vec![format] } else { vec![format, linear] },
        };
        surface.configure(&descriptors.device, &config);
        Self { surface, config, supersample, lanczos: None, gpu, epoch: 0 }
    }

    fn view(&self, texture: &wgpu::SurfaceTexture) -> wgpu::TextureView {
        texture.texture.create_view(&wgpu::TextureViewDescriptor { format: Some(self.format()), ..Default::default() })
    }
}

#[derive(Debug)]
struct CanvasFrame {
    texture: wgpu::SurfaceTexture,
    view: wgpu::TextureView,
}

impl RenderTargetFrame for CanvasFrame {
    fn into_view(self) -> wgpu::TextureView {
        self.view
    }

    fn view(&self) -> &wgpu::TextureView {
        &self.view
    }
}

impl RenderTarget for CanvasTarget {
    type Frame = CanvasFrame;

    /// `width` x `height`: the movie's size, larger than the canvas while supersampling.
    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let ss = self.supersample.get();
        let down = |n: u32| ((f64::from(n) / ss.scale).round() as u32).max(1);
        self.config.width = down(width);
        self.config.height = down(height);
        self.surface.configure(device, &self.config);
        let (format, w, h) = (self.format(), self.config.width, self.config.height);
        let kept = self.lanczos.as_mut().is_some_and(|(l, _)| l.resize(device, format, w, h, ss));
        if !kept {
            self.lanczos = Some((Lanczos::new(device, format, w, h, ss), ss));
        }
        self.epoch += 1;
    }

    /// Frames are drawn into a kept texture (see `lanczos`), so the renderer
    /// may redraw only what changed.
    fn persistent_frame(&self) -> Option<(wgpu::Texture, u64)> {
        if !ruffle_core::inexact::on(ruffle_core::inexact::PARTIAL_REDRAW) {
            return None;
        }
        self.lanczos.as_ref().map(|(l, _)| (l.frame_texture.clone(), self.epoch))
    }

    /// The browser keeps showing a canvas nothing was drawn to.
    fn may_skip_present(&mut self) -> bool {
        ruffle_render_wgpu::damage::flashes().is_empty()
    }

    fn format(&self) -> wgpu::TextureFormat {
        self.config.format.remove_srgb_suffix()
    }

    fn width(&self) -> u32 {
        self.lanczos.as_ref().map_or(self.config.width, |(_, ss)| ss.frame_size(self.config.width, self.config.height).0)
    }

    fn height(&self) -> u32 {
        self.lanczos.as_ref().map_or(self.config.height, |(_, ss)| ss.frame_size(self.config.width, self.config.height).1)
    }

    fn get_next_texture(&mut self) -> Option<CanvasFrame> {
        if let Some(gpu) = &*self.gpu.borrow() {
            gpu.start();
        }
        let texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            state => {
                tracing::warn!("Couldn't acquire surface texture: {state:?}");
                return None;
            }
        };
        let view = match &self.lanczos {
            Some((lanczos, _)) => lanczos.frame.clone(),
            None => self.view(&texture),
        };
        Some(CanvasFrame { texture, view })
    }

    fn submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        command_buffers: I,
        frame: CanvasFrame,
    ) -> wgpu::SubmissionIndex {
        let resolve = self.lanczos.as_ref().map(|(lanczos, _)| lanczos.resolve(device, &self.view(&frame.texture)));
        let index = queue.submit(command_buffers.into_iter().chain(resolve));
        queue.present(frame.texture);
        index
    }
}
