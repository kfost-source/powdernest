//! GPU side shared by the widget and the offscreen renderer: pipelines, buffers and the
//! draw list. Nothing here runs per frame except [`draw`] and (when the camera moved) one
//! small uniform write.

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use bytemuck::{Pod, Zeroable};
use eframe::wgpu;
use wgpu::util::DeviceExt as _;

use crate::cam::{sanitize_volume, Camera, FOV_Y};
use crate::color::{srgb8_to_linear, ACCENT_SRGB, AXIS_SRGB};
use crate::math::{self as m, M4, V3};
use crate::pick::{clip_interval, ray_aabb, valid_triangles, Aabb, Bvh};
use crate::simp::FastMap;
use crate::{DisplayMesh, Scene};

/// Formats and sample count of the render pass the pipelines are used in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PassCfg {
    pub color: wgpu::TextureFormat,
    pub depth: wgpu::TextureFormat,
    pub samples: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct Globals {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    viewport: [f32; 4],
    params: [f32; 4],
    clip: [f32; 4],
    key: [f32; 4],
    fill: [f32; 4],
    accent: [f32; 4],
}

impl Globals {
    /// Whether these globals enable the clip plane.
    pub fn clip_on(&self) -> bool {
        self.clip[1] > 0.5
    }

    /// `size_px` is the viewport size in physical pixels, `scale` the pixels per point.
    pub fn new(cam: &Camera, size_px: [f32; 2], scale: f32, clip_z: Option<f32>, encode_srgb: bool) -> Globals {
        let w = size_px[0].max(1.0);
        let h = size_px[1].max(1.0);
        let (right, up, back) = cam.basis();
        let e = cam.eye();
        let key = m::norm(m::add(m::add(m::scale(back, 0.62), m::scale(up, 0.62)), m::scale(right, -0.48)));
        let fill = m::norm(m::add(m::add(m::scale(back, 0.45), m::scale(up, -0.25)), m::scale(right, 0.85)));
        let accent = srgb8_to_linear(ACCENT_SRGB);
        let clip = clip_z.filter(|z| z.is_finite());
        Globals {
            view_proj: cam.view_proj(w / h),
            eye: [e[0], e[1], e[2], 2.0 * (FOV_Y * 0.5).tan() / h],
            viewport: [w, h, if encode_srgb { 1.0 } else { 0.0 }, 0.0],
            params: [OUTLINE_WIDTH * scale, scale, 0.0, 0.0],
            clip: [clip.unwrap_or(0.0), if clip.is_some() { 1.0 } else { 0.0 }, 0.0, 0.0],
            key: [key[0], key[1], key[2], 0.60],
            fill: [fill[0], fill[1], fill[2], 0.16],
            accent: [accent[0], accent[1], accent[2], 1.0],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Inst {
    model: [[f32; 4]; 4],
    color: [f32; 3],
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LineInst {
    /// xyz start, w width (points).
    a: [f32; 4],
    /// xyz end, w kind (0 plain, 1 on the clip plane).
    b: [f32; 4],
    color: [f32; 4],
    /// Screen offsets of both ends, points (x right, y up).
    off: [f32; 4],
}

/// Width of the selection outline in points.
const OUTLINE_WIDTH: f32 = 3.0;

const FLAG_SELECTED: u32 = 1;
const FLAG_HOVERED: u32 = 2;
const FLAG_MIRRORED: u32 = 4;

pub(crate) struct Pipelines {
    mesh: wgpu::RenderPipeline,
    /// Parts while the clip plane is on (writes fragment depth for cut interiors).
    mesh_clip: wgpu::RenderPipeline,
    outline: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    /// Lines without a depth test: the faint "ghost" of the axis triad behind parts.
    xray: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// The target is a "gamma" (non-sRGB) format, so the shader encodes its linear result.
    pub encode_srgb: bool,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device, cfg: PassCfg) -> Pipelines {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pn-view shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("view.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pn-view globals layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Globals>() as u64),
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pn-view pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let pos_attrs = wgpu::vertex_attr_array![0 => Float32x3];
        let inst_attrs = wgpu::vertex_attr_array![1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x3, 6 => Uint32];
        let normal_attrs = wgpu::vertex_attr_array![7 => Float32x3];
        let line_attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4];
        let pos_layout = wgpu::VertexBufferLayout {
            array_stride: 12,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &pos_attrs,
        };
        let inst_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Inst>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &inst_attrs,
        };
        let normal_layout = wgpu::VertexBufferLayout {
            array_stride: 12,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &normal_attrs,
        };
        let line_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<LineInst>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &line_attrs,
        };

        let multisample = wgpu::MultisampleState { count: cfg.samples.max(1), mask: !0, alpha_to_coverage_enabled: false };
        let depth = |write: bool, compare: wgpu::CompareFunction| {
            Some(wgpu::DepthStencilState {
                format: cfg.depth,
                depth_write_enabled: Some(write),
                depth_compare: Some(compare),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            })
        };
        let primitive = |cull: Option<wgpu::Face>| wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: cull,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        };
        let opaque = [Some(wgpu::ColorTargetState { format: cfg.color, blend: None, write_mask: wgpu::ColorWrites::ALL })];
        let blended = [Some(wgpu::ColorTargetState {
            format: cfg.color,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })];

        let mesh_pipeline = |label: &str, fragment: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_mesh"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[Some(pos_layout.clone()), Some(inst_layout.clone())],
                },
                // No culling: with the clip plane on, back faces are the cut interiors.
                primitive: primitive(None),
                depth_stencil: depth(true, wgpu::CompareFunction::Less),
                multisample,
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &opaque,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let mesh = mesh_pipeline("pn-view parts", "fs_mesh");
        let mesh_clip = mesh_pipeline("pn-view parts (clipped)", "fs_mesh_clip");
        let outline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("pn-view outline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_outline"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(pos_layout), Some(inst_layout), Some(normal_layout)],
            },
            primitive: primitive(Some(wgpu::Face::Front)),
            depth_stencil: depth(true, wgpu::CompareFunction::Less),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_outline"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &opaque,
            }),
            multiview_mask: None,
            cache: None,
        });
        let line_pipeline = |label: &str, compare: wgpu::CompareFunction| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_line"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[Some(line_layout.clone())],
                },
                primitive: primitive(None),
                depth_stencil: depth(false, compare),
                multisample,
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_line"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &blended,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let lines = line_pipeline("pn-view lines", wgpu::CompareFunction::LessEqual);
        let xray = line_pipeline("pn-view ghost lines", wgpu::CompareFunction::Always);
        Pipelines { mesh, mesh_clip, outline, lines, xray, layout, encode_srgb: !cfg.color.is_srgb() }
    }
}

struct MeshBufs {
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    index_count: u32,
}

/// One unique mesh: its source, GPU buffers and lazily built acceleration data.
struct MeshEntry {
    src: Arc<DisplayMesh>,
    /// Bounds in the mesh's own frame (finite positions only).
    aabb: Aabb,
    bufs: Option<MeshBufs>,
    /// Built the first time a pick ray reaches this mesh.
    bvh: OnceLock<Bvh>,
    /// Smooth normals for the selection outline, built the first time the mesh is selected.
    normals: OnceLock<Option<wgpu::Buffer>>,
}

impl MeshEntry {
    fn new(device: &wgpu::Device, src: &Arc<DisplayMesh>) -> MeshEntry {
        let aabb = Aabb::of_points(&src.positions);
        let max_bytes = device.limits().max_buffer_size;
        let n = src.positions.len();
        let all_valid = src.indices.iter().all(|&i| (i as usize) < n);
        let filtered: Vec<u32>;
        let indices: &[u32] = if all_valid {
            &src.indices[..src.indices.len() / 3 * 3]
        } else {
            filtered = valid_triangles(src).flatten().collect();
            &filtered
        };
        let fits = (n as u64) * 12 <= max_bytes && (indices.len() as u64) * 4 <= max_bytes && indices.len() <= u32::MAX as usize;
        let bufs = (!indices.is_empty() && n > 0 && !aabb.is_empty() && fits).then(|| MeshBufs {
            vbuf: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("pn-view positions"),
                contents: bytemuck::cast_slice(&src.positions),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            ibuf: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("pn-view indices"),
                contents: bytemuck::cast_slice(indices),
                usage: wgpu::BufferUsages::INDEX,
            }),
            index_count: indices.len() as u32,
        });
        MeshEntry { src: Arc::clone(src), aabb, bufs, bvh: OnceLock::new(), normals: OnceLock::new() }
    }

    fn normals(&self, device: &wgpu::Device) -> Option<&wgpu::Buffer> {
        self.normals
            .get_or_init(|| {
                let normals = smooth_normals(&self.src);
                (!normals.is_empty()).then(|| {
                    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("pn-view outline normals"),
                        contents: bytemuck::cast_slice(&normals),
                        usage: wgpu::BufferUsages::VERTEX,
                    })
                })
            })
            .as_ref()
    }
}

/// Angle-weighted vertex normals, shared between vertices at the same position, so that the
/// outline shell stays closed even for meshes with duplicated vertices ("triangle soup").
pub(crate) fn smooth_normals(mesh: &DisplayMesh) -> Vec<[f32; 3]> {
    let pos = &mesh.positions;
    let mut group = vec![0u32; pos.len()];
    let mut map: FastMap<[u32; 3], u32> = FastMap::default();
    for (i, p) in pos.iter().enumerate() {
        // +0.0 folds -0.0 onto 0.0.
        let key = [(p[0] + 0.0).to_bits(), (p[1] + 0.0).to_bits(), (p[2] + 0.0).to_bits()];
        let next = map.len() as u32;
        group[i] = *map.entry(key).or_insert(next);
    }
    let mut acc = vec![[0.0f32; 3]; map.len()];
    for t in valid_triangles(mesh) {
        let p = [pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]];
        let n = m::norm(m::cross(m::sub(p[1], p[0]), m::sub(p[2], p[0])));
        if n == [0.0; 3] {
            continue;
        }
        for k in 0..3 {
            let e1 = m::norm(m::sub(p[(k + 1) % 3], p[k]));
            let e2 = m::norm(m::sub(p[(k + 2) % 3], p[k]));
            let angle = m::dot(e1, e2).clamp(-1.0, 1.0).acos();
            let a = &mut acc[group[t[k] as usize] as usize];
            *a = m::add(*a, m::scale(n, angle));
        }
    }
    group.iter().map(|&g| m::norm(acc[g as usize])).collect()
}

/// A placed instance, prepared for drawing and picking.
struct ItemRec {
    mesh: usize,
    model: M4,
    /// World → mesh frame; `None` for a singular transform (drawn, but not pickable).
    inv: Option<M4>,
    color: [f32; 3],
    id: u32,
    /// World-space bounds.
    aabb: Aabb,
    mirrored: bool,
}

pub(crate) struct Batch {
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    index_count: u32,
    instances: Range<u32>,
}

pub(crate) struct OutlineDraw {
    vbuf: wgpu::Buffer,
    nbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    index_count: u32,
    instance: u32,
}

/// Everything one frame draws. Immutable; rebuilt only when the scene or highlight changes.
pub(crate) struct DrawList {
    bind: wgpu::BindGroup,
    inst: Option<wgpu::Buffer>,
    batches: Vec<Batch>,
    outlines: Vec<OutlineDraw>,
    lines: Option<wgpu::Buffer>,
    counts: LineCounts,
    draw_labels: bool,
}

/// Issue the draw calls. Viewport and scissor are whatever the caller has set.
/// `clip_on` must say whether the globals currently enable the clip plane.
pub(crate) fn draw(p: &Pipelines, d: &DrawList, clip_on: bool, rp: &mut wgpu::RenderPass<'_>) {
    rp.set_bind_group(0, &d.bind, &[]);
    if let Some(inst) = &d.inst {
        if !d.batches.is_empty() {
            rp.set_pipeline(if clip_on { &p.mesh_clip } else { &p.mesh });
            rp.set_vertex_buffer(1, inst.slice(..));
            for b in &d.batches {
                rp.set_vertex_buffer(0, b.vbuf.slice(..));
                rp.set_index_buffer(b.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                rp.draw_indexed(0..b.index_count, 0, b.instances.clone());
            }
        }
        if !d.outlines.is_empty() {
            rp.set_pipeline(&p.outline);
            rp.set_vertex_buffer(1, inst.slice(..));
            for o in &d.outlines {
                rp.set_vertex_buffer(0, o.vbuf.slice(..));
                rp.set_vertex_buffer(2, o.nbuf.slice(..));
                rp.set_index_buffer(o.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                rp.draw_indexed(0..o.index_count, 0, o.instance..o.instance + 1);
            }
        }
    }
    if let Some(lines) = &d.lines {
        let c = d.counts;
        let labels = if d.draw_labels { c.labels } else { 0 };
        rp.set_vertex_buffer(0, lines.slice(..));
        if c.plain + labels > 0 {
            rp.set_pipeline(&p.lines);
            rp.draw(0..6, 0..c.plain + labels);
        }
        let ghost_start = c.plain + c.labels;
        let ghosts = c.ghost_axes + if d.draw_labels { c.ghost_labels } else { 0 };
        if ghosts > 0 {
            rp.set_pipeline(&p.xray);
            rp.draw(0..6, ghost_start..ghost_start + ghosts);
        }
    }
}

/// Layout of the line instance buffer: `[plain][labels][ghost axes][ghost labels]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LineCounts {
    plain: u32,
    labels: u32,
    ghost_axes: u32,
    ghost_labels: u32,
}

/// Result of a pick ray.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hit {
    pub id: u32,
    pub t: f32,
    /// Centre of the world bounding box of the item that was hit.
    pub center: V3,
}

/// Length of the axis triad for a (sanitised) build volume.
pub(crate) fn axis_length(volume: [f32; 3]) -> f32 {
    let v = sanitize_volume(volume);
    0.13 * v[0].max(v[1]).max(v[2])
}

/// Spacing of the floor grid: 10 mm, coarser or finer only for extreme volumes.
pub(crate) fn grid_step(volume: [f32; 3]) -> f32 {
    let v = sanitize_volume(volume);
    let span = v[0].max(v[1]);
    let mut step = 10.0f32;
    while span / step > 150.0 {
        step *= 10.0;
    }
    while span / step < 2.5 && step > 1e-3 {
        step /= 10.0;
    }
    step
}

/// Wireframe box, floor grid, clip rectangle, axis triad; then the stroked axis letters; then
/// faint copies of triad and letters that are drawn without a depth test, so the triad stays
/// readable when a part sits in front of the origin.
fn build_lines(volume: [f32; 3]) -> (Vec<LineInst>, LineCounts) {
    let v = sanitize_volume(volume);
    let mut out: Vec<LineInst> = Vec::new();
    fn line(out: &mut Vec<LineInst>, a: V3, b: V3, width: f32, color: [f32; 4], kind: f32, off: [f32; 4]) {
        out.push(LineInst { a: [a[0], a[1], a[2], width], b: [b[0], b[1], b[2], kind], color, off });
    }
    let none = [0.0; 4];

    // Floor grid: quiet minor lines, every fifth a little stronger.
    let step = grid_step(v);
    let grid = [0.80, 0.84, 0.92];
    for axis in 0..2 {
        let n = (v[axis] / step).ceil() as i64;
        for k in 1..n.min(2000) {
            let x = k as f32 * step;
            if x >= v[axis] - step * 1e-3 {
                break;
            }
            let alpha = if k % 5 == 0 { 0.19 } else { 0.095 };
            let c = [grid[0], grid[1], grid[2], alpha];
            if axis == 0 {
                line(&mut out, [x, 0.0, 0.0], [x, v[1], 0.0], 1.0, c, 0.0, none);
            } else {
                line(&mut out, [0.0, x, 0.0], [v[0], x, 0.0], 1.0, c, 0.0, none);
            }
        }
    }

    // Build volume: the floor rectangle a little stronger than the rest of the box.
    let corner = |i: usize| [if i & 1 == 0 { 0.0 } else { v[0] }, if i & 2 == 0 { 0.0 } else { v[1] }, if i & 4 == 0 { 0.0 } else { v[2] }];
    const EDGES: [(usize, usize); 12] = [(0, 1), (1, 3), (3, 2), (2, 0), (4, 5), (5, 7), (7, 6), (6, 4), (0, 4), (1, 5), (3, 7), (2, 6)];
    for (k, (a, b)) in EDGES.iter().enumerate() {
        let alpha = if k < 4 { 0.50 } else { 0.30 };
        line(&mut out, corner(*a), corner(*b), 1.2, [0.80, 0.84, 0.92, alpha], 0.0, none);
    }

    // Clip-plane rectangle (placed at the clip height by the shader, hidden when clipping is off).
    let accent = srgb8_to_linear(ACCENT_SRGB);
    for (a, b) in &EDGES[0..4] {
        line(&mut out, corner(*a), corner(*b), 1.2, [accent[0], accent[1], accent[2], 0.55], 1.0, none);
    }

    // Axis triad at the origin.
    let len = axis_length(v);
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for (k, axis) in axes.iter().enumerate() {
        let c = srgb8_to_linear(AXIS_SRGB[k]);
        line(&mut out, [0.0; 3], m::scale(*axis, len), 2.4, [c[0], c[1], c[2], 0.95], 0.0, none);
    }
    let plain = out.len() as u32;

    // Letters X, Y, Z as strokes around a point just beyond each axis tip (offsets in points).
    const X: [[f32; 4]; 2] = [[-3.0, -4.0, 3.0, 4.0], [-3.0, 4.0, 3.0, -4.0]];
    const Y: [[f32; 4]; 3] = [[-3.0, 4.0, 0.0, 0.0], [3.0, 4.0, 0.0, 0.0], [0.0, 0.0, 0.0, -4.5]];
    const Z: [[f32; 4]; 3] = [[-3.0, 4.0, 3.0, 4.0], [3.0, 4.0, -3.0, -4.0], [-3.0, -4.0, 3.0, -4.0]];
    let letters: [&[[f32; 4]]; 3] = [&X, &Y, &Z];
    for (k, axis) in axes.iter().enumerate() {
        let c = srgb8_to_linear(AXIS_SRGB[k]);
        let anchor = m::scale(*axis, len * LABEL_REACH);
        for s in letters[k] {
            line(&mut out, anchor, anchor, 1.4, [c[0], c[1], c[2], 0.95], 0.0, *s);
        }
    }
    let labels = out.len() as u32 - plain;

    // Ghosts: the triad (the last three plain lines) and the letters again, faint.
    let ghost = |l: &LineInst| LineInst { color: [l.color[0], l.color[1], l.color[2], l.color[3] * 0.30], ..*l };
    let ghost_axes: Vec<LineInst> = out[plain as usize - 3..plain as usize].iter().map(ghost).collect();
    let ghost_labels: Vec<LineInst> = out[plain as usize..].iter().map(ghost).collect();
    let counts = LineCounts { plain, labels, ghost_axes: ghost_axes.len() as u32, ghost_labels: ghost_labels.len() as u32 };
    out.extend(ghost_axes);
    out.extend(ghost_labels);
    (out, counts)
}

/// Axis labels sit at this multiple of the axis length from the origin.
pub(crate) const LABEL_REACH: f32 = 1.2;

/// Scene state on the GPU plus what picking needs on the CPU.
pub(crate) struct Gfx {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub pipes: Arc<Pipelines>,
    globals_buf: wgpu::Buffer,
    bind: wgpu::BindGroup,
    last_globals: Option<Globals>,

    meshes: Vec<Arc<MeshEntry>>,
    items: Vec<ItemRec>,
    volume: [f32; 3],
    bounds: Aabb,

    inst_buf: Option<wgpu::Buffer>,
    inst_capacity: usize,
    line_buf: Option<wgpu::Buffer>,
    line_counts: LineCounts,
    draw_labels: bool,

    /// Highlight state the instance buffer was last written with.
    uploaded: Option<(Option<u32>, Option<u32>)>,
    list: Arc<DrawList>,
}

impl Gfx {
    /// `draw_labels`: draw the stroked X/Y/Z letters (the widget draws egui text instead).
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, cfg: PassCfg, draw_labels: bool) -> Gfx {
        let pipes = Arc::new(Pipelines::new(&device, cfg));
        let globals_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pn-view globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pn-view globals"),
            layout: &pipes.layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals_buf.as_entire_binding() }],
        });
        let list = Arc::new(DrawList {
            bind: bind.clone(),
            inst: None,
            batches: Vec::new(),
            outlines: Vec::new(),
            lines: None,
            counts: LineCounts::default(),
            draw_labels,
        });
        let mut gfx = Gfx {
            device,
            queue,
            pipes,
            globals_buf,
            bind,
            last_globals: None,
            meshes: Vec::new(),
            items: Vec::new(),
            volume: [f32::NAN; 3],
            bounds: Aabb::EMPTY,
            inst_buf: None,
            inst_capacity: 0,
            line_buf: None,
            line_counts: LineCounts::default(),
            draw_labels,
            uploaded: None,
            list,
        };
        gfx.set_scene(&Scene { meshes: Vec::new(), items: Vec::new(), build_volume_mm: [1.0; 3] });
        gfx
    }

    /// Sanitised build volume of the current scene.
    pub fn volume(&self) -> [f32; 3] {
        self.volume
    }

    /// Bounding sphere (centre, radius) of the build volume and all items.
    pub fn bounding_sphere(&self) -> (V3, f32) {
        let c = self.bounds.center();
        (c, m::len(m::sub(self.bounds.max, c)).max(1e-3))
    }

    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    /// Triangles drawn per frame, all instances counted.
    pub fn triangle_count(&self) -> u64 {
        self.items.iter().map(|it| self.meshes[it.mesh].bufs.as_ref().map_or(0, |b| b.index_count as u64 / 3)).sum()
    }

    /// Replace the scene. Meshes that are the same `Arc` as before keep their GPU buffers
    /// and picking structures; everything else is uploaded now.
    pub fn set_scene(&mut self, scene: &Scene) {
        // Unique meshes, reusing entries by pointer identity (the entry keeps the Arc alive,
        // so an address can never be reused by a different mesh while we hold it).
        let mut known: FastMap<usize, Arc<MeshEntry>> = FastMap::default();
        for e in self.meshes.drain(..) {
            known.insert(Arc::as_ptr(&e.src) as usize, e);
        }
        let mut meshes = Vec::with_capacity(scene.meshes.len());
        for src in &scene.meshes {
            let key = Arc::as_ptr(src) as usize;
            let entry = match known.get(&key) {
                Some(e) => Arc::clone(e),
                None => {
                    let e = Arc::new(MeshEntry::new(&self.device, src));
                    known.insert(key, Arc::clone(&e));
                    e
                }
            };
            meshes.push(entry);
        }
        drop(known);
        self.meshes = meshes;

        let volume = sanitize_volume(scene.build_volume_mm);
        let mut bounds = Aabb { min: [0.0; 3], max: volume };

        self.items.clear();
        for it in &scene.items {
            let Some(entry) = self.meshes.get(it.mesh) else { continue };
            if entry.bufs.is_none() || !m::finite4x4(&it.transform) {
                continue;
            }
            let mut aabb = Aabb::EMPTY;
            for c in entry.aabb.corners() {
                let w = m::xform_point(&it.transform, c);
                if m::finite3(w) {
                    aabb.grow(w);
                }
            }
            if aabb.is_empty() {
                continue;
            }
            bounds.union(&aabb);
            let clampc = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 };
            self.items.push(ItemRec {
                mesh: it.mesh,
                model: it.transform,
                inv: m::inverse(&it.transform),
                color: [clampc(it.color[0]), clampc(it.color[1]), clampc(it.color[2])],
                id: it.id,
                aabb,
                mirrored: m::det3(&it.transform) < 0.0,
            });
        }
        // Group by mesh so every unique mesh is one instanced draw.
        self.items.sort_by_key(|it| it.mesh);
        // Far-away stray items must not blow up the depth range: cap the bounds.
        let cap = m::len(volume) * 20.0;
        for k in 0..3 {
            bounds.min[k] = bounds.min[k].max(-cap);
            bounds.max[k] = bounds.max[k].min(volume[k] + cap);
        }
        self.bounds = bounds;

        if self.volume != volume || self.line_buf.is_none() {
            self.volume = volume;
            let (lines, counts) = build_lines(volume);
            self.line_buf = (!lines.is_empty()).then(|| {
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("pn-view lines"),
                    contents: bytemuck::cast_slice(&lines),
                    usage: wgpu::BufferUsages::VERTEX,
                })
            });
            self.line_counts = counts;
        }

        if self.items.len() > self.inst_capacity || self.inst_buf.is_none() {
            let cap = self.items.len().max(16).next_power_of_two();
            self.inst_buf = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pn-view instances"),
                size: (cap * std::mem::size_of::<Inst>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.inst_capacity = cap;
        }
        self.uploaded = None;
    }

    /// Bring the instance buffer and draw list up to date with the highlight state.
    /// Does nothing (no upload, no allocation) when nothing changed.
    pub fn refresh(&mut self, selected: Option<u32>, hovered: Option<u32>) {
        if self.uploaded == Some((selected, hovered)) {
            return;
        }
        self.uploaded = Some((selected, hovered));

        let insts: Vec<Inst> = self
            .items
            .iter()
            .map(|it| {
                let mut flags = 0;
                if selected == Some(it.id) {
                    flags |= FLAG_SELECTED;
                }
                if hovered == Some(it.id) {
                    flags |= FLAG_HOVERED;
                }
                if it.mirrored {
                    flags |= FLAG_MIRRORED;
                }
                Inst { model: it.model, color: it.color, flags }
            })
            .collect();
        if let (Some(buf), false) = (&self.inst_buf, insts.is_empty()) {
            self.queue.write_buffer(buf, 0, bytemuck::cast_slice(&insts));
        }

        let mut batches = Vec::new();
        let mut outlines = Vec::new();
        let mut start = 0usize;
        while start < self.items.len() {
            let mesh = self.items[start].mesh;
            let mut end = start + 1;
            while end < self.items.len() && self.items[end].mesh == mesh {
                end += 1;
            }
            let entry = &self.meshes[mesh];
            if let Some(b) = &entry.bufs {
                batches.push(Batch {
                    vbuf: b.vbuf.clone(),
                    ibuf: b.ibuf.clone(),
                    index_count: b.index_count,
                    instances: start as u32..end as u32,
                });
                for (i, it) in self.items[start..end].iter().enumerate() {
                    if selected == Some(it.id) {
                        if let Some(nbuf) = entry.normals(&self.device) {
                            outlines.push(OutlineDraw {
                                vbuf: b.vbuf.clone(),
                                nbuf: nbuf.clone(),
                                ibuf: b.ibuf.clone(),
                                index_count: b.index_count,
                                instance: (start + i) as u32,
                            });
                        }
                    }
                }
            }
            start = end;
        }
        self.list = Arc::new(DrawList {
            bind: self.bind.clone(),
            inst: self.inst_buf.clone(),
            batches,
            outlines,
            lines: self.line_buf.clone(),
            counts: self.line_counts,
            draw_labels: self.draw_labels,
        });
    }

    /// Write the camera uniform if it differs from what the GPU already has.
    /// Returns whether anything was written.
    pub fn write_globals(&mut self, g: &Globals) -> bool {
        if self.last_globals.as_ref() == Some(g) {
            return false;
        }
        self.queue.write_buffer(&self.globals_buf, 0, bytemuck::bytes_of(g));
        self.last_globals = Some(*g);
        true
    }

    /// The current draw list (call [`Self::refresh`] first).
    pub fn list(&self) -> Arc<DrawList> {
        Arc::clone(&self.list)
    }

    /// Nearest item hit by the ray `o + t d`, honouring the clip plane.
    pub fn pick(&self, o: V3, d: V3, clip_z: Option<f32>) -> Option<Hit> {
        if !m::finite3(o) || !m::finite3(d) || d == [0.0; 3] {
            return None;
        }
        let (t0, t1) = clip_interval(o, d, clip_z.filter(|z| z.is_finite()))?;
        // Bounding boxes first, nearest entry first.
        let mut cands: Vec<(f32, usize)> = Vec::new();
        for (i, it) in self.items.iter().enumerate() {
            if let Some((enter, _)) = ray_aabb(o, d, &it.aabb, t0, t1) {
                cands.push((enter, i));
            }
        }
        cands.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut best: Option<(f32, usize)> = None;
        for (enter, i) in cands {
            let limit = best.map_or(t1, |b| b.0);
            if enter > limit {
                break;
            }
            let it = &self.items[i];
            let Some(inv) = &it.inv else { continue };
            let entry = &self.meshes[it.mesh];
            // The ray in the mesh's frame; the parameter t is unchanged by an affine map.
            let (lo, ld) = (m::xform_point(inv, o), m::xform_dir(inv, d));
            let bvh = entry.bvh.get_or_init(|| Bvh::build(&entry.src));
            if let Some(t) = bvh.raycast(&entry.src.positions, lo, ld, t0, limit) {
                best = Some((t, i));
            }
        }
        best.map(|(t, i)| Hit { id: self.items[i].id, t, center: self.items[i].aabb.center() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes;

    #[test]
    fn smooth_normals_weld_duplicated_vertices() {
        // A cube as triangle soup: every triangle has its own three vertices.
        let cube = shapes::cuboid([2.0, 2.0, 2.0]);
        let mut soup = DisplayMesh { positions: Vec::new(), indices: Vec::new() };
        for (k, &i) in cube.indices.iter().enumerate() {
            soup.positions.push(cube.positions[i as usize]);
            soup.indices.push(k as u32);
        }
        let n = smooth_normals(&soup);
        assert_eq!(n.len(), soup.positions.len());
        let s = 1.0 / 3.0f32.sqrt();
        for (p, n) in soup.positions.iter().zip(&n) {
            // Every corner normal points along the corner's diagonal.
            for k in 0..3 {
                let want = if p[k] > 1.0 { s } else { -s };
                assert!((n[k] - want).abs() < 1e-4, "corner {p:?}: normal {n:?}");
            }
        }
        // Degenerate input gives zero normals, not NaN.
        let bad = DisplayMesh { positions: vec![[1.0; 3]; 3], indices: vec![0, 1, 2, 5, 5, 5] };
        assert!(smooth_normals(&bad).iter().all(|n| *n == [0.0; 3]));
    }

    /// Picking against a whole scene: boxes first, then triangles, nearest hit, clip plane.
    #[test]
    fn scene_picking_honours_the_clip_plane() {
        let (device, queue) = match crate::off::device() {
            Ok(d) => d,
            Err(e) if std::env::var_os("PN_VIEW_SKIP_GPU").is_some() => {
                eprintln!("skipping: {e}");
                return;
            }
            Err(e) => panic!("no graphics device: {e}"),
        };
        let cfg = PassCfg { color: wgpu::TextureFormat::Rgba8Unorm, depth: wgpu::TextureFormat::Depth32Float, samples: 4 };
        let mut gfx = Gfx::new(device, queue, cfg, false);
        let scene = shapes::demo_scene();
        gfx.set_scene(&scene);
        assert_eq!(gfx.item_count(), 13);
        assert_eq!(gfx.triangle_count(), 7 * 12 + 6 * (2 * 96 * 47));

        let down = [0.0, 0.0, -1.0];
        // Part 9 is a sphere (centre 20,20,55, radius 15) resting on part 0 (a box up to z = 40).
        let hit = gfx.pick([20.0, 12.0, 200.0], down, None).expect("hit from above");
        let top = 55.0 + (225.0f32 - 64.0).sqrt();
        assert_eq!(hit.id, 9);
        assert!((hit.t - (200.0 - top)).abs() < 0.05, "t = {}", hit.t);
        // Clipped at 50 mm the ray enters through the cut and lands on the inside of the sphere.
        let hit = gfx.pick([20.0, 12.0, 200.0], down, Some(50.0)).expect("hit through the cut");
        let bottom = 55.0 - (225.0f32 - 64.0).sqrt();
        assert_eq!(hit.id, 9);
        assert!((hit.t - (200.0 - bottom)).abs() < 0.05, "t = {}", hit.t);
        // Clipped just below the sphere, the box underneath is hit.
        let hit = gfx.pick([20.0, 12.0, 200.0], down, Some(41.0)).expect("hit below the sphere");
        assert_eq!(hit.id, 0);
        assert!((hit.t - 160.0).abs() < 1e-3);
        // Clipped below everything in that column: nothing.
        assert_eq!(gfx.pick([20.0, 12.0, 200.0], down, Some(-1.0)), None);
        // A column with no part, and a ray that leaves the scene.
        assert_eq!(gfx.pick([2.0, 50.0, 200.0], down, None), None);
        assert_eq!(gfx.pick([20.0, 12.0, 200.0], [0.0, 0.0, 1.0], None), None);
        // A horizontal ray along +X at y = 20, z = 20 meets part 0 first (its -X face at x = 5).
        let hit = gfx.pick([-50.0, 20.0, 20.0], [1.0, 0.0, 0.0], None).expect("side hit");
        assert_eq!(hit.id, 0);
        assert!((hit.t - 55.0).abs() < 1e-3);
        // The rotated box (part 12) is found through its transform: straight down on its axis.
        let hit = gfx.pick([82.0, 84.0, 200.0], down, None).expect("rotated box");
        assert_eq!(hit.id, 12);
        assert!((hit.t - 123.0).abs() < 1e-3);
        // Degenerate rays never panic.
        assert_eq!(gfx.pick([f32::NAN, 0.0, 0.0], down, None), None);
        assert_eq!(gfx.pick([0.0; 3], [0.0; 3], Some(f32::NAN)), None);

        // Highlight state only costs an upload when it changes.
        gfx.refresh(Some(9), None);
        let a = gfx.list();
        gfx.refresh(Some(9), None);
        assert!(Arc::ptr_eq(&a, &gfx.list()), "an unchanged highlight must not rebuild the draw list");
        gfx.refresh(Some(9), Some(3));
        assert!(!Arc::ptr_eq(&a, &gfx.list()));
        // Same camera, same uniform: nothing is written.
        let cam = Camera::framing(gfx.volume(), crate::ViewPreset::Iso, 1.6);
        let g = Globals::new(&cam, [1280.0, 800.0], 1.0, None, true);
        assert!(gfx.write_globals(&g));
        assert!(!gfx.write_globals(&g));

        // Replacing the scene with the same meshes keeps their GPU buffers.
        let before: Vec<*const MeshEntry> = gfx.meshes.iter().map(Arc::as_ptr).collect();
        gfx.set_scene(&scene);
        let after: Vec<*const MeshEntry> = gfx.meshes.iter().map(Arc::as_ptr).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn line_set_is_sane() {
        for v in [[100.0, 100.0, 100.0], [300.0, 250.0, 320.0], [10.0, 10.0, 10.0], [0.0, f32::NAN, -5.0], [1.0e9, 5.0, 5.0]] {
            let (lines, c) = build_lines(v);
            assert_eq!(lines.len() as u32, c.plain + c.labels + c.ghost_axes + c.ghost_labels);
            assert_eq!((c.labels, c.ghost_axes, c.ghost_labels), (8, 3, 8));
            assert!(c.plain >= 12 + 4 + 3 && c.plain < 5000, "{v:?}: {} lines", c.plain);
            assert!(lines.iter().all(|l| l.a.iter().chain(&l.b).chain(&l.color).chain(&l.off).all(|x| x.is_finite())));
        }
        assert_eq!(grid_step([100.0, 100.0, 100.0]), 10.0);
        assert_eq!(grid_step([300.0, 300.0, 300.0]), 10.0);
        assert_eq!(grid_step([10.0, 10.0, 10.0]), 1.0);
        // 9 + 9 grid lines for a 100 mm floor.
        let (_, c) = build_lines([100.0, 100.0, 100.0]);
        assert_eq!(c.plain, 18 + 12 + 4 + 3);
    }
}
