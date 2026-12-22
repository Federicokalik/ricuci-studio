// SPDX-License-Identifier: AGPL-3.0-or-later

//! The stitch renderer: a wgpu paint callback inside the egui render pass
//! (ADR 0003, ADR 0012).
//!
//! - **One pipeline, one call.** Every [`SegmentInstance`] of the mesh is one
//!   instance of the vertex buffer. The vertex shader expands it into six
//!   vertices for the segment and, for the needle points of the Punti view,
//!   six more for the dot at `b`: `draw(0..12, 0..n)` draws the whole design.
//!   The dot vertices collapse off screen when the view or the segment does
//!   not ask for a dot, so a second draw and a second uniform are not needed.
//! - **Upload once per generation.** The callback holds the mesh and the
//!   design generation; `prepare` rebuilds the instance buffer only when the
//!   generation changes and checks `max_buffer_size` first. Every frame only
//!   writes the 64-byte uniform.
//! - **WebGL2 only.** Vertex buffer per instance, one uniform buffer, no
//!   storage buffer, no compute, no push constants (ADR 0012, point 1). The
//!   uniform is four aligned `vec4` values.
//! - **Colours.** Instance colours and the theme's `ink2` are sRGB like egui.
//!   The pipeline selects `fs_main_linear_framebuffer` on an sRGB target and
//!   converts to linear in the shader, as egui-wgpu does; on a gamma target
//!   `fs_main_gamma_framebuffer` writes the values as they are.

use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

use eframe::egui::epaint::PaintCallbackInfo;
use eframe::egui::{Color32, Rect};
use eframe::egui_wgpu::wgpu::util::{BufferInitDescriptor, DeviceExt as _};
use eframe::egui_wgpu::wgpu::{
    self, BlendComponent, BlendFactor, BlendOperation, BlendState, BufferUsages, ColorTargetState,
    ColorWrites, CommandBuffer, MultisampleState, PipelineCompilationOptions,
    PipelineLayoutDescriptor, PrimitiveState, PrimitiveTopology, RenderPass,
    RenderPipelineDescriptor, ShaderModuleDescriptor, ShaderSource, ShaderStages, VertexState,
    VertexStepMode,
};
use eframe::egui_wgpu::{CallbackResources, CallbackTrait, RenderState, ScreenDescriptor};
use ricuci_doc::Fabric;

use crate::camera::Camera;
use crate::mesh::{self, SegmentInstance, StitchMesh};
use crate::view::ViewMode;

pub mod fabric;
pub(crate) mod glass;

pub use fabric::{
    FABRIC_GRID_GAIN, FABRIC_UNIFORM_BYTES, FabricUniforms, fabric_color, fabric_id,
    fabric_uniforms,
};

/// Size of the uniform block on both sides, in bytes.
const UNIFORM_BYTES: usize = 64;
/// Vertices emitted for each instance: 6 for the segment, 6 for the dot.
const VERTICES_PER_INSTANCE: u32 = 12;

/// Name of the wgpu backend of the adapter, lowercase, or `"unknown"` before
/// [`install`]. The benchmark line uses it.
static BACKEND: OnceLock<String> = OnceLock::new();

/// The backend of the adapter that [`install`] saw: `"vulkan"`, `"dx12"`,
/// `"gl"`, `"browserwebgpu"`, …, or `"unknown"` before installation.
#[must_use]
pub fn backend_name() -> &'static str {
    BACKEND.get().map_or("unknown", String::as_str)
}

/// The uniform written every frame: four aligned `vec4` values, matching the
/// WGSL struct in `stitches.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Uniforms {
    /// `x`, `y`: size of the callback rectangle in points; `z`: one physical
    /// pixel in points (`1 / pixels_per_point`); `w`: unused.
    viewport: [f32; 4],
    /// `x`, `y`: camera centre in model millimetres; `z`: points per
    /// millimetre; `w`: unused.
    camera: [f32; 4],
    /// `x`: view mode (`ViewMode::shader_mode`); `y`: the Trama playhead
    /// (first faded instance, `u32::MAX` for none); rest unused.
    mode: [u32; 4],
    /// The theme's `ink2` colour of dashed jumps, sRGB normalised.
    ink2: [f32; 4],
}

impl Uniforms {
    /// Little-endian bytes in the order of the WGSL struct.
    #[must_use]
    fn to_bytes(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(UNIFORM_BYTES);
        for v in self.viewport {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in self.camera {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in self.mode {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in self.ink2 {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }
}

/// Maps a model point (millimetres, y up) to callback-local points (origin at
/// the top-left of the callback rectangle, y down). The shader applies the
/// same formula; the unit test compares it with [`Camera::to_screen`].
#[cfg(test)]
fn project_local(
    model: [f32; 2],
    viewport_size_pt: [f32; 2],
    camera_center: [f32; 2],
    points_per_mm: f32,
) -> [f32; 2] {
    let dx = model[0] - camera_center[0];
    let dy = camera_center[1] - model[1];
    [
        viewport_size_pt[0] * 0.5 + dx * points_per_mm,
        viewport_size_pt[1] * 0.5 + dy * points_per_mm,
    ]
}

/// What the canvas draws under the floating glass panels (ADR 0015, point 2):
/// the stage, the hoop field and its grid, in the theme colours. The renderer
/// draws them with the stitches into the texture it blurs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassBackdrop {
    /// Width and height of the hoop field, mm, centred on the origin.
    pub hoop_mm: [f32; 2],
    /// Colour around the hoop.
    pub stage: Color32,
    /// Colour of the hoop field.
    pub field: Color32,
    /// Fine grid lines (every 2.5 mm).
    pub line: Color32,
    /// Coarse grid lines (every 10 mm).
    pub line2: Color32,
    /// Procedural fabric under the field, when the view shows one.
    pub fabric: Option<Fabric>,
}

/// The fabric layer requested for the Realistica view: the fabric, the hoop
/// field it fills and the colours of the grid drawn above it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FabricLayer {
    /// Fabric chosen.
    pub fabric: Fabric,
    /// Width and height of the hoop field, mm, centred on the origin.
    pub hoop_mm: [f32; 2],
    /// Fine grid lines (every 2.5 mm).
    pub line: Color32,
    /// Coarse grid lines (every 10 mm).
    pub line2: Color32,
}

/// Per-frame options of the stitch callback besides the view and the camera.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FrameOptions {
    /// Draw the canvas also into the blurred texture of the glass panels.
    /// `None` without floating panels: no extra work.
    pub glass: Option<GlassBackdrop>,
    /// The Trama playhead: instances from this index on are drawn faded.
    /// `None` draws every instance sewn.
    pub playhead: Option<u32>,
    /// The fabric under the stitches in the Realistica view; `None` keeps the
    /// plain field with no extra pass.
    pub fabric: Option<FabricLayer>,
}

/// A paint callback that draws one design's mesh in the current view.
pub struct StitchCallback {
    /// Generation of the design, to upload its mesh once.
    generation: u64,
    /// The mesh of the design, shared with the document.
    mesh: Arc<StitchMesh>,
    /// Instances to draw.
    instances: u32,
    /// Uniform of the frame.
    uniforms: Uniforms,
    /// Top-left of the callback rectangle in screen points.
    viewport_origin_pt: [f32; 2],
    /// Pixels per point of the screen, sanitised.
    pixels_per_point: f32,
    /// Glass backdrop, playhead and fabric.
    options: FrameOptions,
    /// Uniforms of the fabric pass: `Some` only in the Realistica view with a
    /// fabric chosen.
    fabric: Option<FabricUniforms>,
}

impl StitchCallback {
    /// The callback of `mesh` for one frame: `viewport` is the rectangle of
    /// the canvas in points, `camera` the view, `pixels_per_point` the scale
    /// of the screen, `ink2` the theme colour of the dashed jumps and
    /// `options` the glass backdrop and the playhead.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        generation: u64,
        mesh: Arc<StitchMesh>,
        view: ViewMode,
        camera: &Camera,
        viewport: Rect,
        pixels_per_point: f32,
        ink2: Color32,
        options: &FrameOptions,
    ) -> Self {
        let ppp = if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
            pixels_per_point
        } else {
            1.0
        };
        let [r, g, b, a] = ink2.to_srgba_unmultiplied();
        let uniforms = Uniforms {
            viewport: [viewport.width(), viewport.height(), 1.0 / ppp, 0.0],
            camera: [
                camera.center().x,
                camera.center().y,
                camera.points_per_mm(),
                0.0,
            ],
            mode: [
                view.shader_mode(),
                options.playhead.unwrap_or(u32::MAX),
                0,
                0,
            ],
            ink2: [
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                f32::from(a) / 255.0,
            ],
        };
        let instances = u32::try_from(mesh.instances.len()).unwrap_or(u32::MAX);
        let fabric = if view == ViewMode::Realistic {
            options.fabric.map(|layer| {
                fabric::fabric_uniforms(
                    layer.fabric,
                    [viewport.width(), viewport.height()],
                    [camera.center().x, camera.center().y],
                    camera.points_per_mm(),
                    1.0 / ppp,
                    layer.hoop_mm,
                    layer.line,
                    layer.line2,
                )
            })
        } else {
            None
        };
        Self {
            generation,
            mesh,
            instances,
            uniforms,
            viewport_origin_pt: [viewport.min.x, viewport.min.y],
            pixels_per_point: ppp,
            options: *options,
            fabric,
        }
    }

    /// Number of stitch instances the callback draws.
    #[must_use]
    pub fn instance_count(&self) -> u32 {
        self.instances
    }

    /// Bytes of the stitch uniform written every frame.
    #[must_use]
    pub fn uniform_bytes(&self) -> Vec<u8> {
        self.uniforms.to_bytes()
    }

    /// Uniforms of the fabric pass; `None` when no fabric is drawn.
    #[must_use]
    pub fn fabric_uniforms(&self) -> Option<FabricUniforms> {
        self.fabric
    }
}

/// Resources installed once in `render.renderer.callback_resources`.
struct StitchResources {
    pipeline: wgpu::RenderPipeline,
    /// The same stitches into the half-resolution glass texture (gamma
    /// values, no sRGB conversion).
    pipeline_glass: wgpu::RenderPipeline,
    /// The procedural fabric under the stitches of the Realistica view.
    fabric_pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// Uniform and bind group of the fabric pass.
    fabric_uniform: wgpu::Buffer,
    fabric_bind_group: wgpu::BindGroup,
    /// Uniform and bind group of the stitches into the glass texture.
    glass_stitch_uniform: wgpu::Buffer,
    glass_stitch_bind_group: wgpu::BindGroup,
    /// Glass resources, `None` when the device limits refuse them.
    glass: Option<glass::GlassRenderer>,
    /// Generation whose mesh is in `instance_buffer` (or failed to fit).
    uploaded_generation: Option<u64>,
    instance_buffer: Option<wgpu::Buffer>,
    instance_count: u32,
}

/// Creates the pipeline and stores it in the callback resources of `render`.
///
/// [`crate::RicuciApp::new`] calls it once when the app runs on wgpu. Without
/// it (interface tests) the paint callback draws nothing.
pub fn install(render: &RenderState) {
    let _ = BACKEND.set(format!("{:?}", render.adapter.get_info().backend).to_ascii_lowercase());

    let device = &render.device;
    let target_format = render.target_format;

    // A GPU error (out of memory, a lost device) is logged instead of ending
    // the app: wgpu's default handler panics, and egui-wgpu installs none.
    device.on_uncaptured_error(Arc::new(|error: wgpu::Error| {
        log::warn!("wgpu error: {error}");
    }));

    let limits = device.limits();
    let uniform_size = UNIFORM_BYTES as u64;
    let fabric_uniform_size = fabric::FABRIC_UNIFORM_BYTES as u64;
    if uniform_size > limits.max_buffer_size
        || uniform_size > limits.max_uniform_buffer_binding_size
        || fabric_uniform_size > limits.max_buffer_size
        || fabric_uniform_size > limits.max_uniform_buffer_binding_size
    {
        log::warn!("stitch uniform of {uniform_size} bytes exceeds the device limits; not drawn");
        return;
    }

    let shader = device.create_shader_module(ShaderModuleDescriptor {
        label: Some("ricuci_stitches"),
        source: ShaderSource::Wgsl(Cow::Borrowed(include_str!("stitches.wgsl"))),
    });

    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("ricuci_stitches_bind_group_layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: ShaderStages::VERTEX | ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                has_dynamic_offset: false,
                ty: wgpu::BufferBindingType::Uniform,
                min_binding_size: None,
            },
            count: None,
        }],
    });

    let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ricuci_stitches_uniform"),
        size: UNIFORM_BYTES as u64,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ricuci_stitches_bind_group"),
        layout: &bind_group_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform_buffer.as_entire_binding(),
        }],
    });

    let glass_stitch_uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ricuci_glass_stitches_uniform"),
        size: UNIFORM_BYTES as u64,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let glass_stitch_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ricuci_glass_stitches_bind_group"),
        layout: &bind_group_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: glass_stitch_uniform.as_entire_binding(),
        }],
    });

    let fabric_uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ricuci_fabric_uniform"),
        size: fabric_uniform_size,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let fabric_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ricuci_fabric_bind_group"),
        layout: &bind_group_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: fabric_uniform.as_entire_binding(),
        }],
    });

    let fabric_source = format!(
        "{}\n{}",
        include_str!("fabric.wgsl"),
        include_str!("fabric_pass.wgsl")
    );
    let fabric_shader = device.create_shader_module(ShaderModuleDescriptor {
        label: Some("ricuci_fabric"),
        source: ShaderSource::Wgsl(Cow::Owned(fabric_source)),
    });

    let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
        label: Some("ricuci_stitches_pipeline_layout"),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });

    const ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
        0 => Float32x2, // a
        1 => Float32x2, // b
        2 => Unorm8x4,  // rgba
        3 => Uint32,    // kind
    ];
    let vertex_buffers = [Some(wgpu::VertexBufferLayout {
        array_stride: SegmentInstance::BYTES as u64,
        step_mode: VertexStepMode::Instance,
        attributes: &ATTRIBUTES,
    })];

    let blend = BlendState {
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
    };
    let fragment_entry = if target_format.is_srgb() {
        "fs_main_linear_framebuffer"
    } else {
        "fs_main_gamma_framebuffer"
    };
    let fabric_fragment_entry = if target_format.is_srgb() {
        "fs_fabric_linear_framebuffer"
    } else {
        "fs_fabric_gamma_framebuffer"
    };

    let fabric_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some("ricuci_fabric_pipeline"),
        layout: Some(&pipeline_layout),
        vertex: VertexState {
            module: &fabric_shader,
            entry_point: Some("vs_fabric"),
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
        fragment: Some(wgpu::FragmentState {
            module: &fabric_shader,
            entry_point: Some(fabric_fragment_entry),
            compilation_options: PipelineCompilationOptions::default(),
            targets: &[Some(ColorTargetState {
                format: target_format,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some("ricuci_stitches_pipeline"),
        layout: Some(&pipeline_layout),
        vertex: VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: PipelineCompilationOptions::default(),
            buffers: &vertex_buffers,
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
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(fragment_entry),
            compilation_options: PipelineCompilationOptions::default(),
            targets: &[Some(ColorTargetState {
                format: target_format,
                blend: Some(blend),
                write_mask: ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    // The same stitches drawn into the glass texture (`Rgba8Unorm`, gamma
    // values written as they are).
    let pipeline_glass = device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some("ricuci_glass_stitches_pipeline"),
        layout: Some(&pipeline_layout),
        vertex: VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: PipelineCompilationOptions::default(),
            buffers: &vertex_buffers,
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
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main_gamma_framebuffer"),
            compilation_options: PipelineCompilationOptions::default(),
            targets: &[Some(ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: Some(blend),
                write_mask: ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let glass = glass::GlassRenderer::new(device, target_format);
    let resources = StitchResources {
        pipeline,
        pipeline_glass,
        fabric_pipeline,
        uniform_buffer,
        bind_group,
        fabric_uniform,
        fabric_bind_group,
        glass_stitch_uniform,
        glass_stitch_bind_group,
        glass,
        uploaded_generation: None,
        instance_buffer: None,
        instance_count: 0,
    };
    render.renderer.write().callback_resources.insert(resources);
}

impl CallbackTrait for StitchCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen_descriptor: &ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<CommandBuffer> {
        let Some(resources) = callback_resources.get_mut::<StitchResources>() else {
            return Vec::new();
        };

        if resources.uploaded_generation != Some(self.generation) {
            resources.uploaded_generation = Some(self.generation);
            resources.instance_buffer = None;
            resources.instance_count = 0;

            if self.instances > 0 && !self.mesh.instances.is_empty() {
                // The size is known before the bytes are built: a mesh too
                // large for the device costs no copy.
                let size = (self.mesh.instances.len() as u64)
                    .saturating_mul(SegmentInstance::BYTES as u64);
                let max_buffer_size = device.limits().max_buffer_size;
                if size > max_buffer_size {
                    log::warn!(
                        "stitch mesh of {} instances ({size} bytes) exceeds max_buffer_size {max_buffer_size}; not drawn",
                        self.instances
                    );
                } else {
                    let bytes = mesh::to_bytes(&self.mesh.instances);
                    let buffer = device.create_buffer_init(&BufferInitDescriptor {
                        label: Some("ricuci_stitch_instances"),
                        contents: &bytes,
                        usage: BufferUsages::VERTEX,
                    });
                    resources.instance_buffer = Some(buffer);
                    resources.instance_count = self.instances;
                }
            }
        }

        queue.write_buffer(&resources.uniform_buffer, 0, &self.uniforms.to_bytes());

        if let Some(fabric) = self.fabric {
            queue.write_buffer(&resources.fabric_uniform, 0, &fabric.to_bytes());
        }

        if let Some(backdrop) = self.options.glass {
            let mut glass_uniforms = self.uniforms;
            // One half-resolution pixel spans two physical pixels, so the
            // antialias feather is twice as wide in points.
            glass_uniforms.viewport[2] = self.uniforms.viewport[2] * 2.0;
            queue.write_buffer(
                &resources.glass_stitch_uniform,
                0,
                &glass_uniforms.to_bytes(),
            );
            if let Some(glass) = resources.glass.as_mut() {
                let canvas = glass::GlassCanvas {
                    origin_pt: self.viewport_origin_pt,
                    size_pt: [self.uniforms.viewport[0], self.uniforms.viewport[1]],
                    camera_center_mm: [self.uniforms.camera[0], self.uniforms.camera[1]],
                    points_per_mm: self.uniforms.camera[2],
                    pixels_per_point: self.pixels_per_point,
                };
                glass.render_canvas(
                    device,
                    queue,
                    egui_encoder,
                    screen_descriptor,
                    &backdrop,
                    &canvas,
                    &resources.pipeline_glass,
                    &resources.glass_stitch_bind_group,
                    resources.instance_buffer.as_ref(),
                    resources.instance_count,
                );
            }
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: PaintCallbackInfo,
        render_pass: &mut RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        let Some(resources) = callback_resources.get::<StitchResources>() else {
            return;
        };
        if self.fabric.is_some() {
            render_pass.set_pipeline(&resources.fabric_pipeline);
            render_pass.set_bind_group(0, &resources.fabric_bind_group, &[]);
            render_pass.draw(0..fabric::FABRIC_VERTICES, 0..1);
        }
        let Some(buffer) = resources.instance_buffer.as_ref() else {
            return;
        };
        let count = resources.instance_count;
        if count == 0 {
            return;
        }
        render_pass.set_pipeline(&resources.pipeline);
        render_pass.set_bind_group(0, &resources.bind_group, &[]);
        render_pass.set_vertex_buffer(0, buffer.slice(..));
        render_pass.draw(0..VERTICES_PER_INSTANCE, 0..count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Pos2, Vec2};

    #[test]
    fn the_cpu_projection_matches_the_camera() {
        let mut camera = Camera::new();
        camera.set_zoom(2.5);
        camera.set_center(Vec2::new(12.0, -8.0));
        let viewport = Rect::from_min_size(Pos2::new(40.0, 20.0), Vec2::new(800.0, 600.0));
        let size = [viewport.width(), viewport.height()];
        let center = [camera.center().x, camera.center().y];
        let scale = camera.points_per_mm();

        for model in [
            [0.0, 0.0],
            [50.0, 50.0],
            [-50.0, -50.0],
            [12.5, -3.0],
            [123.25, -45.75],
        ] {
            let ours = project_local(model, size, center, scale);
            let expected =
                camera.to_screen(Vec2::new(model[0], model[1]), viewport) - viewport.min.to_vec2();
            assert!(
                (ours[0] - expected.x).abs() < 1e-3 && (ours[1] - expected.y).abs() < 1e-3,
                "{model:?}: {ours:?} vs {expected:?}"
            );
        }
    }

    #[test]
    fn the_uniform_bytes_match_the_wgsl_layout() {
        let uniforms = Uniforms {
            viewport: [1.0, 2.0, 3.0, 4.0],
            camera: [5.0, 6.0, 7.0, 8.0],
            mode: [0, 1, 2, 3],
            ink2: [0.1, 0.2, 0.3, 0.4],
        };
        let bytes = uniforms.to_bytes();
        assert_eq!(bytes.len(), UNIFORM_BYTES);
        assert_eq!(&bytes[0..4], &1.0f32.to_le_bytes());
        assert_eq!(&bytes[32..36], &0u32.to_le_bytes());
        assert_eq!(&bytes[36..40], &1u32.to_le_bytes());
        assert_eq!(&bytes[40..44], &2u32.to_le_bytes());
        assert_eq!(&bytes[44..48], &3u32.to_le_bytes());
        assert_eq!(&bytes[48..52], &0.1f32.to_le_bytes());
    }

    #[test]
    fn the_playhead_goes_into_the_uniform() {
        let mesh = Arc::new(StitchMesh::default());
        let camera = Camera::new();
        let viewport = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 80.0));
        let none = StitchCallback::new(
            1,
            Arc::clone(&mesh),
            ViewMode::Stitches,
            &camera,
            viewport,
            1.0,
            Color32::TRANSPARENT,
            &FrameOptions::default(),
        );
        assert_eq!(none.uniforms.mode[1], u32::MAX);

        let some = StitchCallback::new(
            1,
            mesh,
            ViewMode::Outlines,
            &camera,
            viewport,
            1.0,
            Color32::TRANSPARENT,
            &FrameOptions {
                glass: None,
                playhead: Some(7),
                fabric: None,
            },
        );
        assert_eq!(some.uniforms.mode[0], ViewMode::Outlines.shader_mode());
        assert_eq!(some.uniforms.mode[1], 7);
    }

    #[test]
    fn without_a_fabric_the_callback_is_the_plain_one() {
        let mut mesh = StitchMesh::default();
        mesh.instances.push(SegmentInstance {
            a: [0.0, 0.0],
            b: [10.0, 5.0],
            rgba: [255, 0, 0, 255],
            kind: crate::mesh::SegmentKind::Stitch,
            vector: false,
        });
        let mesh = Arc::new(mesh);
        let camera = Camera::new();
        let viewport = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 80.0));
        let layer = FabricLayer {
            fabric: Fabric::Denim,
            hoop_mm: [100.0, 100.0],
            line: Color32::TRANSPARENT,
            line2: Color32::TRANSPARENT,
        };
        let with_fabric = FrameOptions {
            fabric: Some(layer),
            ..FrameOptions::default()
        };
        // Without a fabric the callback is the plain one in every view, and
        // with a fabric the stitch instances and their uniform stay the same:
        // only the Realistica view draws the fabric pass.
        for view in ViewMode::ALL {
            let plain = StitchCallback::new(
                1,
                Arc::clone(&mesh),
                view,
                &camera,
                viewport,
                1.0,
                Color32::TRANSPARENT,
                &FrameOptions::default(),
            );
            assert!(plain.fabric.is_none());
            assert_eq!(plain.instance_count(), 1);
            assert_eq!(plain.uniforms.to_bytes().len(), UNIFORM_BYTES);
            let with = StitchCallback::new(
                1,
                Arc::clone(&mesh),
                view,
                &camera,
                viewport,
                1.0,
                Color32::TRANSPARENT,
                &with_fabric,
            );
            assert_eq!(with.fabric.is_some(), view == ViewMode::Realistic);
            assert_eq!(with.instance_count(), plain.instance_count());
            assert_eq!(with.uniforms.to_bytes(), plain.uniforms.to_bytes());
            if let Some(fabric) = with.fabric {
                assert_eq!(fabric.field[2], fabric_id(Fabric::Denim) as f32);
            }
        }
    }
}
