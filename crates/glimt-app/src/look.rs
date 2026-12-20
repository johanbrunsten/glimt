//! How pages are coloured: as they are, inverted or sepia (decision D-020).
//!
//! The rendered textures are the same in every mode; only how they are drawn
//! differs, so changing mode costs nothing. Sepia is a tint. Inverting needs
//! a shader of our own: it turns light into dark but keeps the hues, and
//! pictures are then drawn on top as they were.

use eframe::egui::{self, pos2, Color32, Painter, Rect, TextureId};
use eframe::egui_wgpu::{self, CallbackTrait, RenderState};
use glimt_core::{Area, PageSize};
use std::sync::Arc;
use wgpu::util::DeviceExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageMode {
    Normal,
    Inverted,
    Sepia,
}

/// White and black paper become these when inverted. Pure black and white
/// next to each other are tiring to read.
const DARK_PAPER: [u8; 3] = [0x1B, 0x1C, 0x1F];
const LIGHT_INK: [u8; 3] = [0xE9, 0xE8, 0xE5];
const SEPIA_PAPER: Color32 = Color32::from_rgb(0xF4, 0xE8, 0xD0);

/// Pictures that cover this much of a page are the page itself: a scan.
const SCANNED: f32 = 0.8;
/// More pictures than this are hardly photographs.
const MAX_PICTURES: usize = 500;

/// The pictures to leave alone when the page is inverted.
pub fn keep_pictures(areas: Vec<Area>, size: PageSize) -> Vec<Area> {
    let on_page = |(l, t, r, b): Area| {
        let w = (r.min(size.width) - l.max(0.0)).max(0.0);
        let h = (b.min(size.height) - t.max(0.0)).max(0.0);
        w * h
    };
    let covered: f32 = areas.iter().copied().map(on_page).sum();
    if areas.len() > MAX_PICTURES || covered >= SCANNED * size.width * size.height {
        return Vec::new();
    }
    areas
}

/// The current mode, and what is needed to draw in it.
pub struct Look {
    pub mode: PageMode,
    /// `None` without a window, in tests.
    gpu: Option<Gpu>,
}

struct Gpu {
    state: RenderState,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

impl Look {
    pub fn new(state: Option<&RenderState>) -> Self {
        Self {
            mode: PageMode::Normal,
            gpu: state.map(|s| Gpu::new(s.clone())),
        }
    }

    /// What an empty page looks like.
    pub fn paper(&self) -> Color32 {
        match self.mode {
            PageMode::Normal => Color32::WHITE,
            PageMode::Inverted => Color32::from_rgb(DARK_PAPER[0], DARK_PAPER[1], DARK_PAPER[2]),
            PageMode::Sepia => SEPIA_PAPER,
        }
    }

    /// Whether the texture can be drawn in this frame. The shader uses the
    /// textures that egui has uploaded, which it does after the frame in
    /// which they are created.
    pub fn has(&self, texture: TextureId) -> bool {
        match &self.gpu {
            Some(gpu) if self.mode == PageMode::Inverted => {
                gpu.state.renderer.read().texture(&texture).is_some()
            }
            _ => true,
        }
    }

    /// Draws parts of a page. `frame` is where the page is on screen, and
    /// `pictures` are on the page in points at `zoom`.
    pub fn draw(
        &self,
        painter: &Painter,
        tiles: &[(TextureId, Rect)],
        frame: Rect,
        pictures: &[Area],
        zoom: f32,
    ) {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let plain = |painter: &Painter, tint: Color32| {
            for (texture, rect) in tiles {
                painter.image(*texture, *rect, uv, tint);
            }
        };
        match (self.mode, &self.gpu) {
            (PageMode::Normal, _) => plain(painter, Color32::WHITE),
            (PageMode::Sepia, _) => plain(painter, SEPIA_PAPER),
            (PageMode::Inverted, None) => plain(painter, Color32::GRAY),
            (PageMode::Inverted, Some(gpu)) => {
                gpu.draw_inverted(painter, tiles);
                for (l, t, r, b) in pictures {
                    let corner = |x: f32, y: f32| frame.min + egui::vec2(x, y) * zoom;
                    let area = Rect::from_min_max(corner(*l, *t), corner(*r, *b));
                    let clip = painter.clip_rect().intersect(area).intersect(frame);
                    if clip.is_positive() {
                        plain(&painter.with_clip_rect(clip), Color32::WHITE);
                    }
                }
            }
        }
    }
}

impl Gpu {
    fn new(state: RenderState) -> Self {
        let device = &state.device;
        let vec3 = |c: [u8; 3]| {
            let [r, g, b] = c.map(|v| f32::from(v) / 255.0);
            format!("vec3<f32>({r:.6}, {g:.6}, {b:.6})")
        };
        let source = SHADER
            .replace("PAPER", &vec3(DARK_PAPER))
            .replace("INK", &vec3(LIGHT_INK));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("invert"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("invert"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        multisampled: false,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("invert"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let format = state.target_format;
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("invert"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("corner"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 16,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(if format.is_srgb() {
                    "inverted_linear"
                } else {
                    "inverted"
                }),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            layout,
            sampler,
            state,
        }
    }

    fn draw_inverted(&self, painter: &Painter, tiles: &[(TextureId, Rect)]) {
        let screen = painter.ctx().content_rect();
        let mut corners = Vec::new();
        let mut textures = Vec::new();
        let renderer = self.state.renderer.read();
        for (id, rect) in tiles {
            let Some(texture) = renderer.texture(id).and_then(|t| t.texture.as_ref()) else {
                continue;
            };
            // Clip space: -1 to 1, upwards.
            let x = |x: f32| (x - screen.min.x) / screen.width() * 2.0 - 1.0;
            let y = |y: f32| 1.0 - (y - screen.min.y) / screen.height() * 2.0;
            for v in [x(rect.min.x), y(rect.min.y), x(rect.max.x), y(rect.max.y)] {
                corners.extend(v.to_ne_bytes());
            }
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            textures.push(
                self.state
                    .device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("invert"),
                        layout: &self.layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(&view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&self.sampler),
                            },
                        ],
                    }),
            );
        }
        drop(renderer);
        if textures.is_empty() {
            return;
        }
        let corners = self
            .state
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("invert"),
                contents: &corners,
                usage: wgpu::BufferUsages::VERTEX,
            });
        painter.add(egui_wgpu::Callback::new_paint_callback(
            screen,
            Inverted {
                pipeline: self.pipeline.clone(),
                corners,
                textures: Arc::new(textures),
            },
        ));
    }
}

/// Tiles to draw inverted.
struct Inverted {
    pipeline: wgpu::RenderPipeline,
    corners: wgpu::Buffer,
    textures: Arc<Vec<wgpu::BindGroup>>,
}

impl CallbackTrait for Inverted {
    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _resources: &egui_wgpu::CallbackResources,
    ) {
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.corners.slice(..));
        for (number, texture) in (0..).zip(self.textures.iter()) {
            pass.set_bind_group(0, texture, &[]);
            pass.draw(0..4, number..number + 1);
        }
    }
}

/// The colour c becomes c + 1 - 2L, where L is its luminance: the luminance
/// is inverted while the differences between red, green and blue remain.
const SHADER: &str = "
struct Corner {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn corner(@builtin(vertex_index) i: u32, @location(0) rect: vec4<f32>) -> Corner {
    let uv = vec2<f32>(f32(i & 1u), f32(i >> 1u));
    return Corner(vec4<f32>(mix(rect.xy, rect.zw, uv), 0.0, 1.0), uv);
}

@group(0) @binding(0) var page: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;

fn color(uv: vec2<f32>) -> vec3<f32> {
    let c = textureSample(page, smooth_sampler, uv).rgb;
    let light = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    let inverted = clamp(c + 1.0 - 2.0 * light, vec3<f32>(0.0), vec3<f32>(1.0));
    return mix(PAPER, INK, inverted);
}

@fragment
fn inverted(in: Corner) -> @location(0) vec4<f32> {
    return vec4<f32>(color(in.uv), 1.0);
}

@fragment
fn inverted_linear(in: Corner) -> @location(0) vec4<f32> {
    let c = color(in.uv);
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(high, low, c <= vec3<f32>(0.04045)), 1.0);
}
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_are_inverted_but_photographs_are_not() {
        let a4 = PageSize::A4;
        let photo = (50.0, 50.0, 300.0, 250.0);
        assert_eq!(keep_pictures(vec![photo], a4), [photo]);
        let whole = (-5.0, -5.0, 600.0, 850.0);
        assert!(keep_pictures(vec![whole], a4).is_empty());
        // A scan is often cut into strips.
        let strip = |i: u8| {
            let y = f32::from(i) * 84.2;
            (0.0, y, 595.0, y + 84.2)
        };
        assert!(keep_pictures((0..10).map(strip).collect(), a4).is_empty());
        // What is outside the page does not count.
        let beside = (-5000.0, 0.0, 20.0, 842.0);
        assert_eq!(keep_pictures(vec![beside], a4), [beside]);
    }
}
