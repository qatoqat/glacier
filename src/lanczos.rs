//! Supersampling: the movie is drawn larger than the window (1.5 or 2 times) and shrunk back
//! with a Lanczos filter (`lanczos.wgsl`), which keeps edges sharper than averaging samples
//! does and smooths everything drawn, bitmaps and text included, not only shape edges.
//! Off, the frame is as large as the window and copied: it is kept, so only what changed is
//! drawn anew (the window's own frames don't keep their pixels).

/// How movies are supersampled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Supersample {
    /// Frame pixels across one window pixel (1: off).
    pub scale: f64,
    /// The filter: Lanczos with 3 or 2 lobes, or 1 for a tent (bilinear).
    pub lobes: f32,
}

impl Supersample {
    pub const OFF: Self = Self { scale: 1.0, lobes: 1.0 };

    /// From the settings: `scale` 0 (off), 15 (1.5x) or 20 (2x); `filter` 3, 2 or 1 (lobes).
    pub fn from_setting(scale: u8, filter: u8) -> Self {
        match scale {
            15 | 20 => Self { scale: f64::from(scale) / 10.0, lobes: f32::from(filter.clamp(1, 3)) },
            _ => Self::OFF,
        }
    }

    /// The frame's size for a window `width` x `height`.
    pub fn frame_size(self, width: u32, height: u32) -> (u32, u32) {
        let up = |n: u32| (f64::from(n) * self.scale).round() as u32;
        (up(width), up(height))
    }
}

/// How thick the outlines of redrawn parts are (F4).
const OUTLINE: u32 = 2;

const MID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[derive(Debug)]
pub struct Lanczos {
    /// What the movie draws into: the frame size (`Supersample::frame_size`).
    pub frame: wgpu::TextureView,
    /// Its texture (readable, for saving frames where the window's own can't be read).
    pub frame_texture: wgpu::Texture,
    format: wgpu::TextureFormat,
    ss: Supersample,
    layout: wgpu::BindGroupLayout,
    /// The two Lanczos passes, across and down; none with the tent filter.
    passes: Option<[wgpu::RenderPipeline; 2]>,
    from_frame: wgpu::BindGroup,
    from_mid: wgpu::BindGroup,
    mid: wgpu::TextureView,
    /// With the tent filter, its single pass instead (`tent.wgsl`).
    tent: Option<Tent>,
    /// What draws over redrawn parts and over a wholly redrawn frame (F4), and their outlines; made
    /// when first shown.
    redrawn: std::cell::OnceCell<[wgpu::RenderPipeline; 5]>,
}

#[derive(Debug)]
struct Tent {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    group: wgpu::BindGroup,
}

/// The parts that depend on the window's size.
struct Sized {
    frame_texture: wgpu::Texture,
    frame: wgpu::TextureView,
    mid: wgpu::TextureView,
    from_frame: wgpu::BindGroup,
    from_mid: wgpu::BindGroup,
    tent_group: Option<wgpu::BindGroup>,
}

fn sized(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    ss: Supersample,
    layout: &wgpu::BindGroupLayout,
    tent: Option<(&wgpu::BindGroupLayout, &wgpu::Sampler)>,
) -> Sized {
    let (frame_width, frame_height) = ss.frame_size(width, height);
    let texture = |label, format, width, height| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    };
    let frame_texture = texture("supersampled frame", format, frame_width, frame_height);
    let frame = frame_texture.create_view(&wgpu::TextureViewDescriptor::default());
    // Not drawn into with the tent filter (else 8 bytes a pixel: 31 MB for a 1920x1012 window at 2x).
    let (mid_width, mid_height) = if tent.is_some() { (1, 1) } else { (width, frame_height) };
    // Float textures can't be drawn into everywhere on the web.
    let mid_format = if tent.is_some() { format } else { MID_FORMAT };
    let mid = texture("supersample pass", mid_format, mid_width, mid_height)
        .create_view(&wgpu::TextureViewDescriptor::default());
    // One pass's scale (source pixels per output pixel) and lobes, padded to 16 bytes.
    let bind = |view: &wgpu::TextureView, scale: f32| {
        let mut bytes = [0u8; 16];
        bytes[..4].copy_from_slice(&scale.to_ne_bytes());
        bytes[4..8].copy_from_slice(&ss.lobes.to_ne_bytes());
        let buffer = wgpu::util::DeviceExt::create_buffer_init(
            device,
            &wgpu::util::BufferInitDescriptor { label: Some("lanczos pass"), contents: &bytes, usage: wgpu::BufferUsages::UNIFORM },
        );
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lanczos"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 1, resource: buffer.as_entire_binding() },
            ],
        })
    };
    let tent_group = tent.map(|(layout, sampler)| {
        let mut bytes = [0u8; 16];
        bytes[..4].copy_from_slice(&(frame_width as f32 / width as f32).to_ne_bytes());
        bytes[4..8].copy_from_slice(&(frame_height as f32 / height as f32).to_ne_bytes());
        let buffer = wgpu::util::DeviceExt::create_buffer_init(
            device,
            &wgpu::util::BufferInitDescriptor { label: Some("tent scale"), contents: &bytes, usage: wgpu::BufferUsages::UNIFORM },
        );
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tent"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&frame) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: buffer.as_entire_binding() },
            ],
        })
    });
    Sized {
        from_frame: bind(&frame, frame_width as f32 / width as f32),
        from_mid: bind(&mid, frame_height as f32 / height as f32),
        tent_group,
        frame_texture,
        frame,
        mid,
    }
}

impl Lanczos {
    /// For a window `width` x `height` showing frames in `format`.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, width: u32, height: u32, ss: Supersample) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lanczos"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(1, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lanczos"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("lanczos.wgsl"));
        let pipeline = |entry: &str, format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let tent = (ss.lobes < 1.5).then(|| {
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("tent"),
                entries: &[
                    entry(
                        0,
                        wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                    ),
                    entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                    entry(2, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
                ],
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("tent"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let shader = device.create_shader_module(wgpu::include_wgsl!("tent.wgsl"));
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("tent"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(match ss.scale {
                        1.0 => "copy",
                        2.0 => "tent_half",
                        _ => "tent",
                    }),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            });
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("tent"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            });
            (pipeline, layout, sampler)
        });
        let s = sized(device, format, width, height, ss, &layout, tent.as_ref().map(|(_, l, s)| (l, s)));
        Self {
            redrawn: Default::default(),
            passes: tent.is_none().then(|| [pipeline("across", MID_FORMAT), pipeline("down", format)]),
            tent: tent.zip(s.tent_group).map(|((pipeline, layout, sampler), group)| Tent { pipeline, layout, sampler, group }),
            format,
            ss,
            layout,
            from_frame: s.from_frame,
            from_mid: s.from_mid,
            frame: s.frame,
            frame_texture: s.frame_texture,
            mid: s.mid,
        }
    }

    /// For a new window size, keeping the pipelines; false (nothing changed) when `format` or
    /// `ss` differ from what this was made for, which needs `new`.
    pub fn resize(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat, width: u32, height: u32, ss: Supersample) -> bool {
        if format != self.format || ss != self.ss {
            return false;
        }
        let s = sized(device, format, width, height, ss, &self.layout, self.tent.as_ref().map(|t| (&t.layout, &t.sampler)));
        if let (Some(t), Some(group)) = (&mut self.tent, s.tent_group) {
            t.group = group;
        }
        self.frame_texture = s.frame_texture;
        self.frame = s.frame;
        self.mid = s.mid;
        self.from_frame = s.from_frame;
        self.from_mid = s.from_mid;
        true
    }

    /// Draws over the parts of `window` redrawn lately, while that is switched on (F4).
    fn show_redrawn(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, window: &wgpu::TextureView) {
        use ruffle_render_wgpu::damage::Redraw;
        let flashes = ruffle_render_wgpu::damage::flashes();
        if flashes.is_empty() {
            return;
        }
        let pipelines = self.redrawn.get_or_init(|| {
            let shader = device.create_shader_module(wgpu::include_wgsl!("tent.wgsl"));
            ["redrawn", "redrawn_whole", "outline", "outline_whole", "outline_skipped"].map(|entry| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(entry),
                    layout: None,
                    vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: self.format,
                            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            })
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: window,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        let (width, height) = (window.texture().width(), window.texture().height());
        let down = |n: u32, most: u32| ((f64::from(n) / self.ss.scale) as u32).min(most);
        for ([x, y, w, h], redraw) in flashes {
            let (left, top) = (down(x, width), down(y, height));
            let (w, h) = (down(x + w, width).saturating_sub(left), down(y + h, height).saturating_sub(top));
            if w == 0 || h == 0 {
                continue;
            }
            let (across, along) = (w.min(OUTLINE), h.min(OUTLINE));
            let sides = [
                (left, top, w, along),
                (left, top + h - along, w, along),
                (left, top, across, h),
                (left + w - across, top, across, h),
            ];
            let (fill, outline) = match redraw {
                Redraw::Part => (Some(0), 2),
                Redraw::Whole => (Some(1), 3),
                Redraw::Skipped => (None, 4),
            };
            let fill = fill.map(|fill| (fill, (left, top, w, h)));
            for (pipeline, (x, y, w, h)) in fill.into_iter().chain(sides.map(|side| (outline, side))) {
                pass.set_pipeline(&pipelines[pipeline]);
                pass.set_scissor_rect(x, y, w, h);
                pass.draw(0..3, 0..1);
            }
        }
    }

    /// Shrinks the frame into `window` (the window's frame, as a view in the frame's format).
    pub fn resolve(&self, device: &wgpu::Device, window: &wgpu::TextureView) -> wgpu::CommandBuffer {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("lanczos") });
        if let Some(Tent { pipeline, group, .. }) = &self.tent {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: window,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
            drop(pass);
            self.show_redrawn(device, &mut encoder, window);
            return encoder.finish();
        }
        let Some([across, down]) = &self.passes else { return encoder.finish() };
        for (target, pipeline, from) in [(&self.mid, across, &self.from_frame), (window, down, &self.from_mid)] {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, from, &[]);
            pass.draw(0..3, 0..1);
        }
        self.show_redrawn(device, &mut encoder, window);
        encoder.finish()
    }
}
