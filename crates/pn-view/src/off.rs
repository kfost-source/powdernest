//! Offscreen rendering to RGBA8, without a window.

use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Wake, Waker};

use eframe::wgpu;

use crate::cam::Camera;
use crate::color::BACKGROUND_SRGB;
use crate::gpu::{self, Gfx, Globals, PassCfg};
use crate::{Scene, ViewPreset};

struct ThreadWaker(std::thread::Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Drive a future to completion on the current thread (wgpu's native futures are ready
/// immediately or after a short wait).
fn block_on<F: Future>(fut: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::park_timeout(std::time::Duration::from_millis(2)),
        }
    }
}

/// One headless device for the whole process, created on first use.
fn device() -> Result<(wgpu::Device, wgpu::Queue), String> {
    static DEVICE: OnceLock<Result<(wgpu::Device, wgpu::Queue), String>> = OnceLock::new();
    DEVICE
        .get_or_init(|| {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
                ..Default::default()
            }))
            .map_err(|e| format!("no graphics adapter available: {e}"))?;
            block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("pn-view offscreen"),
                ..Default::default()
            }))
            .map_err(|e| format!("could not create a graphics device: {e}"))
        })
        .clone()
}

/// Render a scene offscreen to RGBA8 (for tests and screenshots without a window).
///
/// Returns `width * height * 4` bytes, rows top to bottom, sRGB-encoded, alpha 255.
/// The picture is what the widget shows for the same scene, camera preset, clip height and
/// selection (4× MSAA, same shaders), with the axis letters drawn as strokes instead of text.
pub fn render_offscreen(
    scene: &Scene,
    width: u32,
    height: u32,
    preset: ViewPreset,
    clip_z: Option<f32>,
    selected: Option<u32>,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("image size must not be zero".to_owned());
    }
    let (device, queue) = device()?;
    let max = device.limits().max_texture_dimension_2d;
    if width > max || height > max {
        return Err(format!("image size {width}x{height} exceeds the device limit of {max}"));
    }

    // Validation errors become an `Err` instead of a panic.
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

    let cfg = PassCfg { color: wgpu::TextureFormat::Rgba8Unorm, depth: wgpu::TextureFormat::Depth32Float, samples: 4 };
    let mut gfx = Gfx::new(device.clone(), queue.clone(), cfg, true);
    gfx.set_scene(scene);
    gfx.refresh(selected, None);
    let size = [width as f32, height as f32];
    let mut cam = Camera::framing(gfx.volume(), preset, size[0] / size[1]);
    let (center, radius) = gfx.bounding_sphere();
    cam.set_scene_bounds(center, radius);
    let globals = Globals::new(&cam, size, 1.0, clip_z, gfx.pipes.encode_srgb);
    gfx.write_globals(&globals);

    let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let texture = |label: &str, format: wgpu::TextureFormat, samples: u32, usage: wgpu::TextureUsages| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: extent,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
    };
    let msaa = texture("pn-view offscreen msaa", cfg.color, cfg.samples, wgpu::TextureUsages::RENDER_ATTACHMENT);
    let depth = texture("pn-view offscreen depth", cfg.depth, cfg.samples, wgpu::TextureUsages::RENDER_ATTACHMENT);
    let resolve = texture(
        "pn-view offscreen resolve",
        cfg.color,
        1,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let msaa_view = msaa.create_view(&wgpu::TextureViewDescriptor::default());
    let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
    let resolve_view = resolve.create_view(&wgpu::TextureViewDescriptor::default());

    let row = width as u64 * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64;
    let padded = row.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pn-view offscreen readback"),
        size: padded * height as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("pn-view offscreen") });
    {
        // The target is a gamma-space format (like egui's), so the clear colour is given encoded.
        let bg = BACKGROUND_SRGB.map(|c| c as f64 / 255.0);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("pn-view offscreen"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &msaa_view,
                depth_slice: None,
                resolve_target: Some(&resolve_view),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: bg[0], g: bg[1], b: bg[2], a: 1.0 }),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        gpu::draw(&gfx.pipes, &gfx.list(), globals.clip_on(), &mut pass);
    }
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &resolve,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded as u32), rows_per_image: Some(height) },
        },
        extent,
    );
    queue.submit([encoder.finish()]);

    if let Some(err) = block_on(scope.pop()) {
        return Err(format!("graphics validation error: {err}"));
    }

    let (tx, rx) = std::sync::mpsc::channel();
    readback.map_async(wgpu::MapMode::Read, .., move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("device poll failed: {e}"))?;
    rx.recv()
        .map_err(|_| "the readback buffer was never mapped".to_owned())?
        .map_err(|e| format!("could not map the readback buffer: {e}"))?;
    let mapped = readback.get_mapped_range(..).map_err(|e| format!("could not read the readback buffer: {e}"))?;
    let mut out = Vec::with_capacity((row * height as u64) as usize);
    for y in 0..height as usize {
        let start = y * padded as usize;
        out.extend_from_slice(&mapped[start..start + row as usize]);
    }
    drop(mapped);
    readback.unmap();
    // The resolve target is opaque wherever something was drawn or cleared.
    for px in out.chunks_exact_mut(4) {
        px[3] = 255;
    }
    Ok(out)
}
