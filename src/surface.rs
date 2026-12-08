//! One wgpu surface per window, shared by every player shown in it. Creating a fresh surface for
//! each player (Ruffle's `SwapChainTarget`) crashed on quick swaps, because the previous player's
//! surface on the same window was not released yet ("Invalid surface").

use ruffle_render_wgpu::descriptors::Descriptors;
use ruffle_render_wgpu::target::{RenderTarget, RenderTargetFrame};
use ruffle_render_wgpu::utils::{BufferDimensions, capture_image};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use crate::lanczos::{Lanczos, Supersample};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use winit::window::Window;

/// The next frame to save as a PNG, and where to say how it went (the control socket's `shot`).
type Capture = Arc<Mutex<Option<(PathBuf, Sender<String>)>>>;

/// A recording in progress (see `Surface::record`).
#[derive(Debug)]
pub struct Recording {
    dir: PathBuf,
    /// x, y, width, height in window pixels.
    region: (u32, u32, u32, u32),
    until: std::time::Instant,
    every: std::time::Duration,
    next: std::time::Instant,
    count: u32,
    reply: Sender<String>,
}
type Recordings = Arc<Mutex<Option<Recording>>>;

/// The window's surface; none while the system has taken the window's screen away (Android).
type SharedSurface = Arc<Mutex<Option<wgpu::Surface<'static>>>>;

pub struct WindowSurface {
    surface: SharedSurface,
    config: wgpu::SurfaceConfiguration,
    capture: Capture,
    recording: Recordings,
    /// How movies are supersampled (see `crate::lanczos`).
    supersample: Arc<Mutex<Supersample>>,
    /// The next frame is shown even if unchanged (see `SharedTarget::may_skip_present`).
    show_next: Arc<AtomicBool>,
    /// What the last player draws its frames into, and what shows that moved and scaled.
    drawn: Drawn,
    stretch: Stretch,
}

/// The texture frames are drawn into, kept between them.
type Drawn = Arc<Mutex<Option<wgpu::Texture>>>;

/// Shows the last frame moved and scaled, without drawing the movie (while two fingers zoom it).
struct Stretch {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Made when first needed.
    parts: std::cell::OnceCell<(wgpu::RenderPipeline, wgpu::Sampler, wgpu::Buffer)>,
}

impl Stretch {
    fn parts(&self, format: wgpu::TextureFormat) -> &(wgpu::RenderPipeline, wgpu::Sampler, wgpu::Buffer) {
        self.parts.get_or_init(|| {
            let shader = self.device.create_shader_module(wgpu::include_wgsl!("stretch.wgsl"));
            let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("stretch"),
                layout: None,
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[Some(format.into())] }),
                multiview_mask: None,
                cache: None,
            });
            let linear = wgpu::FilterMode::Linear;
            let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: linear, min_filter: linear, ..Default::default() });
            let usage = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
            let place = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("stretch"), size: 16, usage, mapped_at_creation: false });
            (pipeline, sampler, place)
        })
    }
}

impl WindowSurface {
    pub fn new(descriptors: &Descriptors, window: &Arc<Window>) -> anyhow::Result<Self> {
        let surface = descriptors.wgpu_instance.create_surface(window.clone())?;
        let capabilities = surface.get_capabilities(&descriptors.adapter);
        // Flash blends in sRGB space, so like Ruffle prefer a non-sRGB format (or view one as such).
        let format = capabilities
            .formats
            .iter()
            .find(|f| matches!(f, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm))
            .or_else(|| capabilities.formats.first())
            .copied()
            .unwrap_or(wgpu::TextureFormat::Rgba8Unorm);
        let linear = format.remove_srgb_suffix();
        let size = window.inner_size();
        // Readable where the platform allows, for saving frames.
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | (capabilities.usages & wgpu::TextureUsages::COPY_SRC);
        let config = wgpu::SurfaceConfiguration {
            usage,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            // Phones: fewer frames in memory, and a tap shows sooner.
            desired_maximum_frame_latency: if cfg!(target_os = "android") { 1 } else { 2 },
            alpha_mode: capabilities.alpha_modes[0],
            view_formats: if linear == format { vec![format] } else { vec![format, linear] },
        };
        Ok(Self { surface: Arc::new(Mutex::new(Some(surface))), config, capture: Capture::default(), recording: Recordings::default(), supersample: Arc::new(Mutex::new(Supersample::OFF)), show_next: Arc::default(), drawn: Drawn::default(), stretch: Stretch { device: descriptors.device.clone(), queue: descriptors.queue.clone(), parts: Default::default() } })
    }

    /// Saves the next frame drawn to `path` as a PNG, then sends "ok WxH" or an error to `reply`.
    /// Saves `region` (window pixels) of every frame drawn for `seconds` (at most `fps` a second,
    /// 0 for every frame) as numbered PNGs in `dir`; answers on `reply` when done.
    pub fn record(&self, dir: PathBuf, region: (u32, u32, u32, u32), seconds: f64, fps: f64, reply: Sender<String>) {
        let now = std::time::Instant::now();
        let every = if fps > 0.0 { std::time::Duration::from_secs_f64(1.0 / fps) } else { std::time::Duration::ZERO };
        *self.recording.lock().expect("recording lock") =
            Some(Recording { dir, region, until: now + std::time::Duration::from_secs_f64(seconds), every, next: now, count: 0, reply });
    }

    /// The window asked to be drawn (shown, exposed): the next frame is presented even if
    /// nothing in it changed.
    pub fn show_next(&self) {
        self.show_next.store(true, Ordering::Relaxed);
    }

    /// Shows the last frame `scale` times as large and moved by `x`, `y` (the movie's viewport pixels).
    pub fn stretch(&self, scale: f64, x: f64, y: f64) {
        let Some(drawn) = self.drawn.lock().expect("drawn lock").clone() else { return };
        let texture = match self.surface.lock().expect("surface lock").as_ref().map(|s| s.get_current_texture()) {
            Some(wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t)) => t,
            _ => return,
        };
        let format = self.config.format.remove_srgb_suffix();
        let window = texture.texture.create_view(&wgpu::TextureViewDescriptor { format: Some(format), ..Default::default() });
        let (pipeline, sampler, place) = self.stretch.parts(format);
        let (width, height) = (f64::from(drawn.width()), f64::from(drawn.height()));
        // Where in the frame, as a share of it, the window's corner is, and how much of it shows.
        let values = [-x / scale / width, -y / scale / height, 1.0 / scale, 0.0];
        let bytes: Vec<u8> = values.iter().flat_map(|value| (*value as f32).to_le_bytes()).collect();
        let (device, queue) = (&self.stretch.device, &self.stretch.queue);
        queue.write_buffer(place, 0, &bytes);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("stretch"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&drawn.create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: place.as_entire_binding() },
            ],
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("stretch") });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &window,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        queue.submit([encoder.finish()]);
        queue.present(texture);
        // The frame itself comes back even if nothing in it changed.
        self.show_next();
    }

    pub fn capture(&self, path: PathBuf, reply: Sender<String>) {
        *self.capture.lock().expect("capture lock") = Some((path, reply));
    }


    /// Lets go of the window's screen, which the system takes away.
    pub fn suspend(&self) {
        *self.surface.lock().expect("surface lock") = None;
    }

    /// The window has a screen again. Players must be resized then, to set it up.
    pub fn resume(&self, descriptors: &Descriptors, window: &Arc<Window>) -> anyhow::Result<()> {
        *self.surface.lock().expect("surface lock") = Some(descriptors.wgpu_instance.create_surface(window.clone())?);
        Ok(())
    }

    /// How movies are supersampled; their viewport must change to match (`supersample`).
    pub fn set_supersample(&self, ss: Supersample) {
        *self.supersample.lock().expect("supersample lock") = ss;
    }

    pub fn supersample(&self) -> Supersample {
        *self.supersample.lock().expect("supersample lock")
    }

    /// A render target for a new player, sized to the window as it is now.
    pub fn target(&self, device: &wgpu::Device, window: &Window) -> SharedTarget {
        let size = window.inner_size();
        let mut target = SharedTarget {
            surface: self.surface.clone(),
            config: self.config.clone(),
            capture: self.capture.clone(),
            recording: self.recording.clone(),
            supersample: self.supersample.clone(),
            show_next: self.show_next.clone(),
            drawn: self.drawn.clone(),
            lanczos: None,
            epoch: 0,
        };
        let (width, height) = self.supersample().frame_size(size.width.max(1), size.height.max(1));
        target.resize(device, width, height);
        target
    }
}

#[derive(Debug)]
pub struct SharedTarget {
    surface: SharedSurface,
    config: wgpu::SurfaceConfiguration,
    capture: Capture,
    recording: Recordings,
    supersample: Arc<Mutex<Supersample>>,
    show_next: Arc<AtomicBool>,
    drawn: Drawn,
    lanczos: Option<(Lanczos, Supersample)>,
    /// Changes with the supersampled frame texture (see `persistent_frame`).
    epoch: u64,
}

impl SharedTarget {
    /// Copies `texture` (the frame about to be shown) to a PNG at `path`.
    fn read(&self, device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Result<image::RgbaImage, String> {
        if !texture.usage().contains(wgpu::TextureUsages::COPY_SRC) {
            return Err("error: this window's frames can't be read back".into());
        }
        let size = texture.size();
        let dimensions = BufferDimensions::new(size.width as usize, size.height as usize, texture.format());
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame capture"),
            size: dimensions.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame capture") });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(dimensions.padded_bytes_per_row),
                    rows_per_image: None,
                },
            },
            size,
        );
        let index = queue.submit([encoder.finish()]);
        let bgra = matches!(texture.format().remove_srgb_suffix(), wgpu::TextureFormat::Bgra8Unorm);
        let pixels = capture_image(device, &buffer, &dimensions, Some(index), |data, padded| {
            let mut rgba = Vec::with_capacity(dimensions.width * dimensions.height * 4);
            for row in data.chunks(padded as usize) {
                for px in row[..dimensions.unpadded_bytes_per_row].chunks_exact(4) {
                    let (r, b) = if bgra { (px[2], px[0]) } else { (px[0], px[2]) };
                    // The window is opaque whatever its alpha channel says.
                    rgba.extend_from_slice(&[r, px[1], b, 255]);
                }
            }
            rgba
        });
        image::RgbaImage::from_raw(size.width, size.height, pixels).ok_or_else(|| "error: odd frame size".into())
    }

    fn save(&self, device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture, path: &Path) -> String {
        match self.read(device, queue, texture).map(|img| (img.width(), img.height(), img.save(path))) {
            Ok((w, h, Ok(()))) => format!("ok {w}x{h}"),
            Ok((_, _, Err(e))) => format!("error: {e}"),
            Err(e) => e,
        }
    }

    /// One frame of a recording (see `Surface::record`): the region, scaled from window pixels to
    /// the texture's, saved as the next numbered PNG; the reply goes out once it ends.
    fn record_frame(&self, device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) {
        let mut guard = self.recording.lock().expect("recording lock");
        let Some(rec) = guard.as_mut() else { return };
        let now = std::time::Instant::now();
        if now >= rec.until {
            if let Some(rec) = guard.take() {
                let _ = rec.reply.send(format!("ok {} frames in {}", rec.count, rec.dir.display()));
            }
            return;
        }
        if now < rec.next {
            return;
        }
        rec.next = now + rec.every;
        if let Ok(img) = self.read(device, queue, texture) {
            let scale = f64::from(img.width()) / f64::from(self.config.width.max(1));
            let px = |v: u32| (f64::from(v) * scale).round() as u32;
            let (x, y) = (px(rec.region.0).min(img.width()), px(rec.region.1).min(img.height()));
            let (w, h) = (px(rec.region.2).min(img.width() - x), px(rec.region.3).min(img.height() - y));
            let crop = image::imageops::crop_imm(&img, x, y, w, h).to_image();
            let _ = crop.save(rec.dir.join(format!("{:05}.png", rec.count)));
            rec.count += 1;
        }
    }
}

#[derive(Debug)]
pub struct SharedFrame {
    texture: wgpu::SurfaceTexture,
    view: wgpu::TextureView,
}

impl RenderTargetFrame for SharedFrame {
    fn into_view(self) -> wgpu::TextureView {
        self.view
    }

    fn view(&self) -> &wgpu::TextureView {
        &self.view
    }
}

impl RenderTarget for SharedTarget {
    type Frame = SharedFrame;

    /// `width` x `height`: the movie's size, larger than the window's while supersampling.
    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let ss = *self.supersample.lock().expect("supersample lock");
        let down = |n: u32| ((f64::from(n) / ss.scale).round() as u32).max(1);
        self.config.width = down(width);
        self.config.height = down(height);
        if let Some(surface) = &*self.surface.lock().expect("surface lock") {
            surface.configure(device, &self.config);
        }
        let (format, w, h) = (self.format(), self.config.width, self.config.height);
        let kept = self.lanczos.as_mut().is_some_and(|(l, _)| l.resize(device, format, w, h, ss));
        if !kept {
            self.lanczos = Some((Lanczos::new(device, format, w, h, ss), ss));
        }
        *self.drawn.lock().expect("drawn lock") = self.lanczos.as_ref().map(|(l, _)| l.frame_texture.clone());
        static EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.epoch = EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Frames are drawn into a kept texture (see `lanczos`), so the renderer
    /// may redraw only what changed (Misc row "Redraw only what changed").
    fn persistent_frame(&self) -> Option<(wgpu::Texture, u64)> {
        if !ruffle_core::inexact::on(ruffle_core::inexact::PARTIAL_REDRAW) {
            return None;
        }
        self.lanczos.as_ref().map(|(l, _)| (l.frame_texture.clone(), self.epoch))
    }

    /// An unchanged frame is left unshown (the window keeps the last one) unless a capture or
    /// recording waits for it or the window asked to be drawn.
    fn may_skip_present(&mut self) -> bool {
        !self.show_next.swap(false, Ordering::Relaxed)
            && ruffle_render_wgpu::damage::flashes().is_empty()
            && self.capture.lock().expect("capture lock").is_none()
            && self.recording.lock().expect("recording lock").is_none()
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

    fn get_next_texture(&mut self) -> Option<SharedFrame> {
        let current = self.surface.lock().expect("surface lock").as_ref()?.get_current_texture();
        let texture = match current {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            state => {
                tracing::warn!("Couldn't acquire surface texture: {state:?}");
                return None;
            }
        };
        let view = match &self.lanczos {
            Some((lanczos, _)) => lanczos.frame.clone(),
            None => texture.texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(self.format()),
                ..Default::default()
            }),
        };
        Some(SharedFrame { texture, view })
    }

    fn submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        command_buffers: I,
        frame: SharedFrame,
    ) -> wgpu::SubmissionIndex {
        let resolve = self.lanczos.as_ref().map(|(lanczos, _)| {
            let window = frame.texture.texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(self.format()),
                ..Default::default()
            });
            lanczos.resolve(device, &window)
        });
        let index = queue.submit(command_buffers.into_iter().chain(resolve));
        if let Some((path, reply)) = self.capture.lock().expect("capture lock").take() {
            // The window's frame where it can be read, else while supersampling the full-size one.
            let window = &frame.texture.texture;
            let texture = match &self.lanczos {
                Some((l, _)) if !window.usage().contains(wgpu::TextureUsages::COPY_SRC) => &l.frame_texture,
                _ => window,
            };
            let _ = reply.send(self.save(device, queue, texture, &path));
        }
        if self.recording.lock().expect("recording lock").is_some() {
            let window = &frame.texture.texture;
            let texture = match &self.lanczos {
                Some((l, _)) if !window.usage().contains(wgpu::TextureUsages::COPY_SRC) => &l.frame_texture,
                _ => window,
            };
            self.record_frame(device, queue, texture);
        }
        queue.present(frame.texture);
        index
    }
}
