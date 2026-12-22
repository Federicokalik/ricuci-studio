// SPDX-License-Identifier: AGPL-3.0-or-later

//! The blurred glass backdrop of the floating panels (ADR 0015, point 2).
//!
//! With [`FrameOptions::glass`](super::FrameOptions::glass) set, the stitch
//! callback draws the canvas (stage, field, grid and stitches) into a
//! half-resolution texture and blurs it in two separable Gaussian passes. The
//! blurred texture stays in the callback resources; [`GlassCallback`] shows the
//! part under a floating panel, clipped to its rounded corners. Without the
//! texture (tests without a GPU, a GPU error) the callback draws nothing and
//! the panel keeps its translucent tint.
//!
//! WebGL2 only: one render-target texture format (`Rgba8Unorm`, filterable),
//! one sampler, uniform buffers, no storage buffer and no compute.

use std::borrow::Cow;
use std::collections::HashMap;

use eframe::egui::epaint::PaintCallbackInfo;
use eframe::egui::{Color32, CornerRadius, Rect};
use eframe::egui_wgpu::wgpu::{
    self, BindGroup, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendComponent, BlendFactor,
    BlendOperation, BlendState, Buffer, BufferUsages, ColorTargetState, ColorWrites, CommandBuffer,
    Device, Extent3d, FragmentState, LoadOp, MultisampleState, Operations,
    PipelineCompilationOptions, PipelineLayoutDescriptor, PrimitiveState, PrimitiveTopology, Queue,
    RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor,
    Sampler, SamplerBindingType, SamplerDescriptor, ShaderModuleDescriptor, ShaderSource,
    ShaderStages, StoreOp, Texture, TextureDescriptor, TextureDimension, TextureFormat,
    TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor, TextureViewDimension,
    VertexState,
};
use eframe::egui_wgpu::{CallbackResources, CallbackTrait, ScreenDescriptor};

use super::{GlassBackdrop, StitchResources, fabric};

/// Bytes of the glass uniform block: nine aligned `vec4` values.
const GLASS_UNIFORM_BYTES: usize = 144;
/// Number of `f32` words in the glass uniform block.
const GLASS_UNIFORM_WORDS: usize = 36;
/// Number of `vec4` values in the glass uniform block.
const GLASS_UNIFORM_VECS: usize = 9;
/// Kernel radius of the Gaussian at half resolution: 6 half-resolution pixels,
/// about 12 physical pixels at full resolution.
const BLUR_RADIUS_HALF_PX: usize = 6;
/// Feather of the rounded corners of a panel, in points.
const PANEL_FEATHER_PT: f32 = 0.5;
/// Vertices of one stitch instance (segment and dot).
const VERTICES_PER_INSTANCE: u32 = 12;
/// The two triangles of a full-screen triangle strip are replaced by one
/// covering triangle drawn with three vertices.
const FULLSCREEN_VERTICES: u32 = 3;

/// The nine `vec4` values of the glass uniform, matching `glass.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct GlassUniforms {
    words: [f32; GLASS_UNIFORM_WORDS],
}

impl GlassUniforms {
    /// Builds the block from nine `vec4` values; unused vectors are zero.
    fn from_vecs(vectors: [[f32; 4]; GLASS_UNIFORM_VECS]) -> Self {
        let mut words = [0.0; GLASS_UNIFORM_WORDS];
        for (chunk, vector) in words.as_chunks_mut::<4>().0.iter_mut().zip(vectors) {
            *chunk = vector;
        }
        Self { words }
    }

    /// Little-endian bytes in the order of the WGSL struct.
    fn to_bytes(self) -> [u8; GLASS_UNIFORM_BYTES] {
        let mut out = [0u8; GLASS_UNIFORM_BYTES];
        for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.words) {
            *chunk = word.to_le_bytes();
        }
        out
    }
}

/// Normalised sRGB colour with its alpha, as the shaders expect it.
fn srgb_normalized(color: Color32) -> [f32; 4] {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        f32::from(a) / 255.0,
    ]
}

/// Weights of a symmetric Gaussian kernel of `radius` pixels, as
/// `[center, pair_1, ..., pair_radius]`: each pair covers the two taps at
/// `±i`. The full kernel `center + 2 × Σ pairs` sums to 1.
fn gaussian_pair_weights(radius: usize) -> Vec<f32> {
    let sigma = (radius as f32).max(1.0) / 2.0;
    let raw: Vec<f32> = (0..=radius)
        .map(|i| {
            let x = i as f32 / sigma;
            (-0.5 * x * x).exp()
        })
        .collect();
    let side: f32 = raw.iter().skip(1).sum();
    let total = raw.first().copied().unwrap_or(0.0) + 2.0 * side;
    if !total.is_finite() || total <= 0.0 {
        let mut out = vec![0.0; radius + 1];
        if let Some(center) = out.first_mut() {
            *center = 1.0;
        }
        return out;
    }
    raw.into_iter().map(|w| w / total).collect()
}

/// `pixels_per_point` sanitised: a finite positive scale or 1.
fn safe_scale(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        1.0
    }
}

/// The frame camera and viewport of the canvas, in model millimetres and
/// points, for the glass backdrop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct GlassCanvas {
    /// Top-left of the canvas rectangle in screen points.
    pub(super) origin_pt: [f32; 2],
    /// Size of the canvas rectangle in points.
    pub(super) size_pt: [f32; 2],
    /// Camera centre in model millimetres.
    pub(super) camera_center_mm: [f32; 2],
    /// Points per model millimetre.
    pub(super) points_per_mm: f32,
    /// Pixels per point of the screen.
    pub(super) pixels_per_point: f32,
}

/// Key of one floating panel in the uniform slot map: its rectangle in
/// quarter points and its corner radii. A panel keeps its slot across frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PanelKey {
    rect: [i32; 4],
    radii: [u8; 4],
}

impl PanelKey {
    fn new(rect: Rect, radius: CornerRadius) -> Self {
        let quantize = |v: f32| (v * 4.0).round() as i32;
        Self {
            rect: [
                quantize(rect.min.x),
                quantize(rect.min.y),
                quantize(rect.max.x),
                quantize(rect.max.y),
            ],
            radii: [radius.nw, radius.ne, radius.sw, radius.se],
        }
    }
}

/// One panel's uniform buffer and bind group (the blurred texture is part of
/// the bind group, so a texture resize drops the slot and it is rebuilt).
struct PanelSlot {
    uniform: Buffer,
    bind_group: BindGroup,
    generation: u64,
    last_frame: u64,
}

/// The two half-resolution textures: `scene` holds the canvas and ends up
/// blurred, `temp` is the intermediate of the horizontal pass.
struct BlurTextures {
    width: u32,
    height: u32,
    generation: u64,
    _scene_texture: Texture,
    _temp_texture: Texture,
    scene_view: TextureView,
    _temp_view: TextureView,
    blur_h_bind_group: BindGroup,
    blur_v_bind_group: BindGroup,
}

fn create_uniform_buffer(device: &Device, label: &str, size: u64) -> Option<Buffer> {
    let limits = device.limits();
    if size == 0 || size > limits.max_buffer_size || size > limits.max_uniform_buffer_binding_size {
        log::warn!("{label}: uniform of {size} bytes exceeds the device limits; disabled");
        return None;
    }
    Some(device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    }))
}

fn create_bind_group(
    device: &Device,
    layout: &BindGroupLayout,
    uniform: &Buffer,
    view: &TextureView,
    sampler: &Sampler,
    label: &str,
) -> BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(view),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn create_blur_texture(device: &Device, width: u32, height: u32, label: &str) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: Some(label),
        size: Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn opaque_blend() -> BlendState {
    BlendState {
        color: BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::Zero,
            operation: BlendOperation::Add,
        },
        alpha: BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::Zero,
            operation: BlendOperation::Add,
        },
    }
}

fn alpha_blend() -> BlendState {
    BlendState {
        color: BlendComponent {
            src_factor: BlendFactor::SrcAlpha,
            dst_factor: BlendFactor::OneMinusSrcAlpha,
            operation: BlendOperation::Add,
        },
        alpha: BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::OneMinusSrcAlpha,
            operation: BlendOperation::Add,
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn create_fullscreen_pipeline(
    device: &Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    label: &str,
    vertex_entry: &str,
    fragment_entry: &str,
    format: TextureFormat,
    blend: BlendState,
) -> RenderPipeline {
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: VertexState {
            module,
            entry_point: Some(vertex_entry),
            compilation_options: PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..PrimitiveState::default()
        },
        depth_stencil: None,
        multisample: MultisampleState {
            count: 1,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        fragment: Some(FragmentState {
            module,
            entry_point: Some(fragment_entry),
            compilation_options: PipelineCompilationOptions::default(),
            targets: &[Some(ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// The glass pipelines, uniforms, textures and per-panel slots stored in
/// [`StitchResources`].
pub(super) struct GlassRenderer {
    bind_group_layout: BindGroupLayout,
    background_pipeline: RenderPipeline,
    blur_h_pipeline: RenderPipeline,
    blur_v_pipeline: RenderPipeline,
    display_pipeline: RenderPipeline,
    sampler: Sampler,
    backdrop_uniform: Buffer,
    backdrop_bind_group: BindGroup,
    blur_uniform: Buffer,
    blur_pair_weights: [f32; 7],
    _dummy_texture: Texture,
    textures: Option<BlurTextures>,
    next_generation: u64,
    frame: u64,
    panels: HashMap<PanelKey, PanelSlot>,
}

impl GlassRenderer {
    /// Creates the glass resources for `target_format` (the format of egui's
    /// render pass). `None` when a uniform cannot fit the device limits; the
    /// panels then keep their translucent fallback.
    pub(super) fn new(device: &Device, target_format: TextureFormat) -> Option<Self> {
        let uniform_size = GLASS_UNIFORM_BYTES as u64;
        let backdrop_uniform =
            create_uniform_buffer(device, "ricuci_glass_backdrop", uniform_size)?;
        let blur_uniform = create_uniform_buffer(device, "ricuci_glass_blur", uniform_size)?;

        let mut source = String::new();
        source.push_str(include_str!("fabric.wgsl"));
        source.push('\n');
        source.push_str(include_str!("glass.wgsl"));
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("ricuci_glass"),
            source: ShaderSource::Wgsl(Cow::Owned(source)),
        });

        let bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("ricuci_glass_bind_group_layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        has_dynamic_offset: false,
                        ty: wgpu::BufferBindingType::Uniform,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("ricuci_glass_pipeline_layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("ricuci_glass_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..SamplerDescriptor::default()
        });

        // Background bind groups carry a texture slot for the shared layout;
        // the background shader never samples it, so a 1 × 1 dummy is enough.
        let dummy_texture = device.create_texture(&TextureDescriptor {
            label: Some("ricuci_glass_dummy"),
            size: Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let dummy_view = dummy_texture.create_view(&TextureViewDescriptor::default());

        let backdrop_bind_group = create_bind_group(
            device,
            &bind_group_layout,
            &backdrop_uniform,
            &dummy_view,
            &sampler,
            "ricuci_glass_backdrop_bind_group",
        );

        let background_pipeline = create_fullscreen_pipeline(
            device,
            &pipeline_layout,
            &shader,
            "ricuci_glass_background",
            "vs_fullscreen",
            "fs_background",
            TextureFormat::Rgba8Unorm,
            opaque_blend(),
        );
        let blur_h_pipeline = create_fullscreen_pipeline(
            device,
            &pipeline_layout,
            &shader,
            "ricuci_glass_blur_h",
            "vs_fullscreen",
            "fs_blur_h",
            TextureFormat::Rgba8Unorm,
            opaque_blend(),
        );
        let blur_v_pipeline = create_fullscreen_pipeline(
            device,
            &pipeline_layout,
            &shader,
            "ricuci_glass_blur_v",
            "vs_fullscreen",
            "fs_blur_v",
            TextureFormat::Rgba8Unorm,
            opaque_blend(),
        );
        let display_entry = if target_format.is_srgb() {
            "fs_display_linear_framebuffer"
        } else {
            "fs_display_gamma_framebuffer"
        };
        let display_pipeline = create_fullscreen_pipeline(
            device,
            &pipeline_layout,
            &shader,
            "ricuci_glass_display",
            "vs_fullscreen",
            display_entry,
            target_format,
            alpha_blend(),
        );

        let weights = gaussian_pair_weights(BLUR_RADIUS_HALF_PX);
        let mut blur_pair_weights = [0.0; 7];
        for (slot, value) in blur_pair_weights.iter_mut().zip(weights) {
            *slot = value;
        }

        Some(Self {
            bind_group_layout,
            background_pipeline,
            blur_h_pipeline,
            blur_v_pipeline,
            display_pipeline,
            sampler,
            backdrop_uniform,
            backdrop_bind_group,
            blur_uniform,
            blur_pair_weights,
            _dummy_texture: dummy_texture,
            textures: None,
            next_generation: 1,
            frame: 0,
            panels: HashMap::new(),
        })
    }

    fn ensure_textures(&mut self, device: &Device, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 {
            return false;
        }
        let limits = device.limits();
        if width > limits.max_texture_dimension_2d || height > limits.max_texture_dimension_2d {
            log::warn!(
                "glass texture {width}x{height} exceeds max_texture_dimension_2d {}; glass disabled",
                limits.max_texture_dimension_2d
            );
            self.textures = None;
            self.panels.clear();
            return false;
        }
        if self
            .textures
            .as_ref()
            .is_some_and(|t| t.width == width && t.height == height)
        {
            return true;
        }

        let scene_texture = create_blur_texture(device, width, height, "ricuci_glass_scene");
        let temp_texture = create_blur_texture(device, width, height, "ricuci_glass_temp");
        let scene_view = scene_texture.create_view(&TextureViewDescriptor::default());
        let temp_view = temp_texture.create_view(&TextureViewDescriptor::default());
        let blur_h_bind_group = create_bind_group(
            device,
            &self.bind_group_layout,
            &self.blur_uniform,
            &scene_view,
            &self.sampler,
            "ricuci_glass_blur_h_bind_group",
        );
        let blur_v_bind_group = create_bind_group(
            device,
            &self.bind_group_layout,
            &self.blur_uniform,
            &temp_view,
            &self.sampler,
            "ricuci_glass_blur_v_bind_group",
        );
        let generation = self.next_generation;
        self.next_generation = self.next_generation.wrapping_add(1);
        self.textures = Some(BlurTextures {
            width,
            height,
            generation,
            _scene_texture: scene_texture,
            _temp_texture: temp_texture,
            scene_view,
            _temp_view: temp_view,
            blur_h_bind_group,
            blur_v_bind_group,
        });
        self.panels.clear();
        true
    }

    /// Draws the canvas into the half-resolution texture and blurs it with the
    /// two separable passes, in `encoder` (egui's encoder, before the main
    /// render pass). Silently does nothing when the textures cannot fit the
    /// device limits: the panels keep their translucent fallback.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_canvas(
        &mut self,
        device: &Device,
        queue: &Queue,
        encoder: &mut wgpu::CommandEncoder,
        screen: &ScreenDescriptor,
        backdrop: &GlassBackdrop,
        canvas: &GlassCanvas,
        stitch_pipeline: &RenderPipeline,
        stitch_bind_group: &BindGroup,
        instance_buffer: Option<&Buffer>,
        instance_count: u32,
    ) {
        let ppp = safe_scale(canvas.pixels_per_point);
        let screen_px = screen.size_in_pixels;
        if screen_px[0] == 0 || screen_px[1] == 0 {
            return;
        }
        let width = screen_px[0].div_ceil(2).max(1);
        let height = screen_px[1].div_ceil(2).max(1);

        self.frame = self.frame.wrapping_add(1);
        let frame = self.frame;
        self.panels
            .retain(|_, slot| slot.last_frame.saturating_add(1) >= frame);
        if !self.ensure_textures(device, width, height) {
            return;
        }

        let screen_pt = [screen_px[0] as f32 / ppp, screen_px[1] as f32 / ppp];
        let (fabric_id, fabric_mean) = backdrop.fabric.map_or((0.0, [0.0; 4]), |fabric| {
            let mean = fabric::fabric_color(fabric);
            (
                fabric::fabric_id(fabric) as f32,
                [mean[0], mean[1], mean[2], 1.0],
            )
        });
        let backdrop_uniforms = GlassUniforms::from_vecs([
            [
                screen_pt[0],
                screen_pt[1],
                canvas.origin_pt[0],
                canvas.origin_pt[1],
            ],
            [
                canvas.size_pt[0],
                canvas.size_pt[1],
                canvas.camera_center_mm[0],
                canvas.camera_center_mm[1],
            ],
            [
                canvas.points_per_mm,
                backdrop.hoop_mm[0],
                backdrop.hoop_mm[1],
                2.0 / ppp,
            ],
            srgb_normalized(backdrop.stage),
            srgb_normalized(backdrop.field),
            srgb_normalized(backdrop.line),
            srgb_normalized(backdrop.line2),
            [fabric_id, 0.0, 0.0, 0.0],
            fabric_mean,
        ]);
        queue.write_buffer(&self.backdrop_uniform, 0, &backdrop_uniforms.to_bytes());

        let [w0, w1, w2, w3, w4, w5, w6] = self.blur_pair_weights;
        let blur_uniforms = GlassUniforms::from_vecs([
            [1.0 / width as f32, 0.0, 0.0, 1.0 / height as f32],
            [w0, w1, w2, w3],
            [w4, w5, w6, 0.0],
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
        ]);
        queue.write_buffer(&self.blur_uniform, 0, &blur_uniforms.to_bytes());

        let Some(textures) = self.textures.as_ref() else {
            return;
        };

        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("ricuci_glass_canvas"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &textures.scene_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.background_pipeline);
            pass.set_bind_group(0, &self.backdrop_bind_group, &[]);
            pass.draw(0..FULLSCREEN_VERTICES, 0..1);

            if let Some(buffer) = instance_buffer
                && instance_count > 0
            {
                let scale = ppp * 0.5;
                let texture_w = width as f32;
                let texture_h = height as f32;
                let x = (canvas.origin_pt[0] * scale).clamp(0.0, texture_w);
                let y = (canvas.origin_pt[1] * scale).clamp(0.0, texture_h);
                let w = (canvas.size_pt[0] * scale).clamp(0.0, texture_w - x);
                let h = (canvas.size_pt[1] * scale).clamp(0.0, texture_h - y);
                if w > 0.0 && h > 0.0 {
                    pass.set_pipeline(stitch_pipeline);
                    pass.set_bind_group(0, stitch_bind_group, &[]);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.set_viewport(x, y, w, h, 0.0, 1.0);
                    pass.draw(0..VERTICES_PER_INSTANCE, 0..instance_count);
                }
            }
        }

        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("ricuci_glass_blur_h"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &textures._temp_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.blur_h_pipeline);
            pass.set_bind_group(0, &textures.blur_h_bind_group, &[]);
            pass.draw(0..FULLSCREEN_VERTICES, 0..1);
        }

        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("ricuci_glass_blur_v"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &textures.scene_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.blur_v_pipeline);
            pass.set_bind_group(0, &textures.blur_v_bind_group, &[]);
            pass.draw(0..FULLSCREEN_VERTICES, 0..1);
        }
    }

    /// Writes the uniform and bind group of one panel. Called from the
    /// panel's callback `prepare`, after the canvas callback created the
    /// blurred texture for this frame.
    fn prepare_panel(
        &mut self,
        device: &Device,
        queue: &Queue,
        key: &PanelKey,
        uniforms: GlassUniforms,
        generation: u64,
    ) {
        let Some(textures) = self.textures.as_ref() else {
            return;
        };
        if textures.generation != generation {
            return;
        }
        let bytes = uniforms.to_bytes();
        if let Some(slot) = self.panels.get_mut(key)
            && slot.generation == generation
        {
            queue.write_buffer(&slot.uniform, 0, &bytes);
            slot.last_frame = self.frame;
            return;
        }

        let limits = device.limits();
        let size = GLASS_UNIFORM_BYTES as u64;
        if size > limits.max_buffer_size || size > limits.max_uniform_buffer_binding_size {
            log::warn!("glass panel uniform of {size} bytes exceeds the device limits; fallback");
            return;
        }
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ricuci_glass_panel_uniform"),
            size,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = create_bind_group(
            device,
            &self.bind_group_layout,
            &buffer,
            &textures.scene_view,
            &self.sampler,
            "ricuci_glass_panel_bind_group",
        );
        queue.write_buffer(&buffer, 0, &bytes);
        self.panels.insert(
            *key,
            PanelSlot {
                uniform: buffer,
                bind_group,
                generation,
                last_frame: self.frame,
            },
        );
    }
}

/// The paint callback of one floating panel: draws the blurred canvas under
/// its rectangle, masked to its rounded corners, into the main egui render
/// pass (before the panel's translucent tint, which egui paints after it).
pub(crate) struct GlassCallback {
    key: PanelKey,
    rect: Rect,
    radii: [f32; 4],
}

impl GlassCallback {
    /// Creates the callback for `rect` with the corner radii of `radius`.
    #[must_use]
    pub(crate) fn new(rect: Rect, radius: CornerRadius) -> Self {
        Self {
            key: PanelKey::new(rect, radius),
            rect,
            radii: [
                f32::from(radius.nw),
                f32::from(radius.ne),
                f32::from(radius.sw),
                f32::from(radius.se),
            ],
        }
    }
}

impl CallbackTrait for GlassCallback {
    fn prepare(
        &self,
        device: &Device,
        queue: &Queue,
        screen_descriptor: &ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<CommandBuffer> {
        let Some(resources) = callback_resources.get_mut::<StitchResources>() else {
            return Vec::new();
        };
        let Some(glass) = resources.glass.as_mut() else {
            return Vec::new();
        };
        let Some((width, height, generation)) = glass
            .textures
            .as_ref()
            .map(|t| (t.width, t.height, t.generation))
        else {
            return Vec::new();
        };
        let ppp = safe_scale(screen_descriptor.pixels_per_point);
        let scale_x = ppp * 0.5 / width as f32;
        let scale_y = ppp * 0.5 / height as f32;
        let uniforms = GlassUniforms::from_vecs([
            [
                self.rect.min.x,
                self.rect.min.y,
                self.rect.width(),
                self.rect.height(),
            ],
            [scale_x, scale_y, PANEL_FEATHER_PT, 0.0],
            [self.radii[0], self.radii[1], self.radii[2], self.radii[3]],
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
        ]);
        glass.prepare_panel(device, queue, &self.key, uniforms, generation);
        Vec::new()
    }

    fn paint(
        &self,
        _info: PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        let Some(resources) = callback_resources.get::<StitchResources>() else {
            return;
        };
        let Some(glass) = resources.glass.as_ref() else {
            return;
        };
        let Some(textures) = glass.textures.as_ref() else {
            return;
        };
        let Some(slot) = glass.panels.get(&self.key) else {
            return;
        };
        if slot.generation != textures.generation {
            return;
        }
        render_pass.set_pipeline(&glass.display_pipeline);
        render_pass.set_bind_group(0, &slot.bind_group, &[]);
        render_pass.draw(0..FULLSCREEN_VERTICES, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blur_weights_sum_to_one() {
        let weights = gaussian_pair_weights(BLUR_RADIUS_HALF_PX);
        assert_eq!(weights.len(), BLUR_RADIUS_HALF_PX + 1);
        let center = weights.first().copied().unwrap_or(0.0);
        let side: f32 = weights.iter().skip(1).sum();
        let total = center + 2.0 * side;
        assert!((total - 1.0).abs() < 1e-6, "sum {total}");
        assert!(weights.iter().all(|&w| w > 0.0));
        assert!(
            weights.windows(2).all(|pair| pair[0] >= pair[1]),
            "descending"
        );
    }

    #[test]
    fn the_glass_uniform_bytes_match_the_wgsl_layout() {
        let uniforms = GlassUniforms::from_vecs([
            [1.0, 2.0, 3.0, 4.0],
            [5.0, 6.0, 7.0, 8.0],
            [9.0, 10.0, 11.0, 12.0],
            [13.0, 14.0, 15.0, 16.0],
            [17.0, 18.0, 19.0, 20.0],
            [21.0, 22.0, 23.0, 24.0],
            [25.0, 26.0, 27.0, 28.0],
            [29.0, 30.0, 31.0, 32.0],
            [33.0, 34.0, 35.0, 36.0],
        ]);
        let bytes = uniforms.to_bytes();
        assert_eq!(bytes.len(), GLASS_UNIFORM_BYTES);
        assert_eq!(&bytes[0..4], &1.0f32.to_le_bytes());
        assert_eq!(&bytes[140..144], &36.0f32.to_le_bytes());
    }

    #[test]
    fn malformed_scales_fall_back_to_one() {
        assert_eq!(safe_scale(2.0), 2.0);
        assert_eq!(safe_scale(0.0), 1.0);
        assert_eq!(safe_scale(f32::NAN), 1.0);
        assert_eq!(safe_scale(-1.0), 1.0);
    }
}
