//! Offscreen render test: renders the demo scene without a window, checks the pictures and
//! (if a directory is available) writes them as PNG files for visual inspection.
//!
//! The pictures go to `$PN_VIEW_SHOTS` if set, otherwise to `<temp dir>/pn-view-shots`.
//! Set `PN_VIEW_SKIP_GPU=1` to skip on a machine without any graphics adapter.

#![allow(clippy::chunks_exact_to_as_chunks)]

use std::path::PathBuf;

use pn_view::{part_color, render_offscreen, shapes, Scene, ViewPreset, BACKGROUND_SRGB};

const W: u32 = 1280;
const H: u32 = 800;

fn shots_dir() -> PathBuf {
    let dir = std::env::var_os("PN_VIEW_SHOTS").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("pn-view-shots"));
    std::fs::create_dir_all(&dir).expect("create the screenshot directory");
    dir
}

fn write_png(name: &str, width: u32, height: u32, rgba: &[u8]) -> PathBuf {
    let path = shots_dir().join(name);
    let file = std::io::BufWriter::new(std::fs::File::create(&path).expect("create png"));
    let mut enc = png::Encoder::new(file, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("png header");
    writer.write_image_data(rgba).expect("png data");
    path
}

/// A crop of the picture, enlarged without filtering, to judge line quality by eye.
fn write_zoom(name: &str, img: &[u8], x0: u32, y0: u32, w: u32, h: u32, factor: u32) {
    let mut out = vec![0u8; (w * factor * h * factor * 4) as usize];
    for y in 0..h * factor {
        for x in 0..w * factor {
            let src = (((y0 + y / factor) * W + x0 + x / factor) * 4) as usize;
            let dst = ((y * w * factor + x) * 4) as usize;
            out[dst..dst + 4].copy_from_slice(&img[src..src + 4]);
        }
    }
    println!("wrote {}", write_png(name, w * factor, h * factor, &out).display());
}

fn is_background(px: &[u8]) -> bool {
    (0..3).all(|k| (px[k] as i32 - BACKGROUND_SRGB[k] as i32).abs() <= 2)
}

/// Fraction of non-background pixels in a rectangle given in relative coordinates.
fn coverage(img: &[u8], x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let (ax, bx) = ((x0 * W as f32) as usize, (x1 * W as f32) as usize);
    let (ay, by) = ((y0 * H as f32) as usize, (y1 * H as f32) as usize);
    let mut n = 0usize;
    for y in ay..by {
        for x in ax..bx {
            let i = (y * W as usize + x) * 4;
            if !is_background(&img[i..i + 4]) {
                n += 1;
            }
        }
    }
    n as f32 / ((bx - ax) * (by - ay)) as f32
}

fn render(scene: &Scene, preset: ViewPreset, clip: Option<f32>, selected: Option<u32>) -> Option<Vec<u8>> {
    match render_offscreen(scene, W, H, preset, clip, selected) {
        Ok(img) => Some(img),
        Err(e) if std::env::var_os("PN_VIEW_SKIP_GPU").is_some() => {
            eprintln!("skipping the offscreen test: {e}");
            None
        }
        Err(e) => panic!("offscreen rendering failed: {e}"),
    }
}

fn check(name: &str, img: &[u8]) {
    assert_eq!(img.len(), (W * H * 4) as usize, "{name}: wrong buffer size");
    // Not uniform.
    let first = &img[0..4];
    assert!(img.chunks_exact(4).any(|p| p != first), "{name}: the image is uniform");
    // Opaque everywhere.
    assert!(img.chunks_exact(4).all(|p| p[3] == 255), "{name}: alpha is not opaque");
    // The corners are plain background (nothing is drawn there, no gradient).
    for (x, y) in [(2usize, 2usize), (W as usize - 3, 2), (2, H as usize - 3), (W as usize - 3, H as usize - 3)] {
        let i = (y * W as usize + x) * 4;
        assert!(is_background(&img[i..i + 4]), "{name}: corner pixel {:?} is not the background colour", &img[i..i + 3]);
    }
    // The centre region shows parts.
    let c = coverage(img, 0.35, 0.35, 0.65, 0.65);
    assert!(c > 0.25, "{name}: only {:.1}% of the centre region is covered", c * 100.0);
    // And it is not a flood fill either.
    let all = coverage(img, 0.0, 0.0, 1.0, 1.0);
    assert!(all > 0.05 && all < 0.8, "{name}: {:.1}% of the image is covered", all * 100.0);
}

#[test]
fn offscreen_views() {
    let scene = shapes::demo_scene();
    let selected = Some(10);

    let Some(iso) = render(&scene, ViewPreset::Iso, None, selected) else { return };
    check("iso", &iso);
    println!("wrote {}", write_png("iso.png", W, H, &iso).display());
    write_zoom("iso_zoom_selected.png", &iso, 560, 300, 240, 160, 4);
    write_zoom("iso_zoom_origin.png", &iso, 340, 500, 240, 160, 4);

    let top = render(&scene, ViewPreset::Top, None, selected).expect("top view");
    check("top", &top);
    println!("wrote {}", write_png("top.png", W, H, &top).display());

    let clip = render(&scene, ViewPreset::Iso, Some(50.0), selected).expect("clipped view");
    check("iso_clip", &clip);
    println!("wrote {}", write_png("iso_clip.png", W, H, &clip).display());

    let top_clip = render(&scene, ViewPreset::Top, Some(50.0), selected).expect("clipped top view");
    check("top_clip", &top_clip);
    println!("wrote {}", write_png("top_clip.png", W, H, &top_clip).display());

    for (name, preset) in [("front.png", ViewPreset::Front), ("right.png", ViewPreset::Right)] {
        let img = render(&scene, preset, None, None).expect("side view");
        check(name, &img);
        println!("wrote {}", write_png(name, W, H, &img).display());
    }

    // Clipping removes pixels: the clipped picture differs from the full one, and shows less.
    assert_ne!(iso, clip);
    assert!(coverage(&clip, 0.0, 0.0, 1.0, 0.45) < coverage(&iso, 0.0, 0.0, 1.0, 0.45));
    // Selection changes the picture.
    let plain = render(&scene, ViewPreset::Iso, None, None).expect("unselected view");
    assert_ne!(iso, plain);
    // Deterministic.
    let again = render(&scene, ViewPreset::Iso, None, selected).expect("second render");
    assert_eq!(iso, again);
}

#[test]
fn offscreen_odd_scenes() {
    // Empty scene: just the volume outline, grid and axes.
    let empty = Scene { meshes: vec![], items: vec![], build_volume_mm: [300.0, 300.0, 350.0] };
    let Some(img) = render(&empty, ViewPreset::Iso, None, None) else { return };
    let c = coverage(&img, 0.0, 0.0, 1.0, 1.0);
    assert!(c > 0.002 && c < 0.2, "empty scene: {:.2}% covered", c * 100.0);
    println!("wrote {}", write_png("empty_300.png", W, H, &img).display());

    // A tiny build volume frames just like a large one.
    let mut small = shapes::demo_scene();
    small.build_volume_mm = [10.0, 10.0, 10.0];
    for it in &mut small.items {
        for col in &mut it.transform {
            for v in col.iter_mut().take(3) {
                *v *= 0.1;
            }
        }
    }
    let img = render(&small, ViewPreset::Iso, Some(6.0), Some(2)).expect("small volume");
    check("small", &img);
    println!("wrote {}", write_png("small_10.png", W, H, &img).display());

    // Degenerate input must not fail: bad mesh index, empty mesh, NaN transform, zero volume,
    // out-of-range indices, a selected id that does not exist.
    let mut odd = shapes::demo_scene();
    odd.meshes.push(std::sync::Arc::new(pn_view::DisplayMesh::default()));
    odd.meshes.push(std::sync::Arc::new(pn_view::DisplayMesh {
        positions: vec![[0.0; 3], [10.0, 0.0, 0.0], [0.0, 10.0, f32::NAN]],
        indices: vec![0, 1, 2, 0, 1, 77, 1],
    }));
    let id = odd.items.len() as u32;
    let mut item = odd.items[0].clone();
    item.id = id;
    item.mesh = 99;
    odd.items.push(item.clone());
    item.mesh = 2;
    odd.items.push(item.clone());
    item.mesh = 3;
    odd.items.push(item.clone());
    item.mesh = 0;
    item.transform[0][0] = f32::NAN;
    odd.items.push(item.clone());
    item.transform = [[0.0; 4]; 4];
    odd.items.push(item);
    odd.build_volume_mm = [0.0, f32::NAN, -3.0];
    render(&odd, ViewPreset::Top, Some(f32::NAN), Some(12345)).expect("odd scene renders");
    assert!(render_offscreen(&odd, 0, 10, ViewPreset::Iso, None, None).is_err());
    assert!(render_offscreen(&odd, 1, 1, ViewPreset::Iso, None, None).is_ok());
}

/// A swatch of the first 24 part colours on the viewport background, flat (no shading).
#[test]
fn palette_swatch() {
    let (cols, rows, cell, gap) = (12u32, 2u32, 72u32, 12u32);
    let (w, h) = (gap + cols * (cell + gap), gap + rows * (cell + gap));
    let mut img = vec![0u8; (w * h * 4) as usize];
    for px in img.chunks_exact_mut(4) {
        px.copy_from_slice(&[BACKGROUND_SRGB[0], BACKGROUND_SRGB[1], BACKGROUND_SRGB[2], 255]);
    }
    let enc = |v: f32| {
        let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (s.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    for i in 0..(cols * rows) {
        let c = part_color(i as usize);
        let (cx, cy) = (gap + (i % cols) * (cell + gap), gap + (i / cols) * (cell + gap));
        for y in cy..cy + cell {
            for x in cx..cx + cell {
                let k = ((y * w + x) * 4) as usize;
                img[k..k + 3].copy_from_slice(&[enc(c[0]), enc(c[1]), enc(c[2])]);
            }
        }
    }
    println!("wrote {}", write_png("palette.png", w, h, &img).display());
}
