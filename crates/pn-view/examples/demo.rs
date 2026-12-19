//! Interactive demo of the pn-view viewport.
//!
//! ```text
//! cargo run -p pn-view --example demo --release
//! cargo run -p pn-view --example demo --release -- --stress        # 500 parts, about 2 million triangles
//! cargo run -p pn-view --example demo --release -- --log-frames    # print the painted-frame count every second
//! cargo run -p pn-view --example demo --release -- --selftest DIR  # scripted input, window screenshots into DIR, then exit
//! ```
//!
//! Left drag orbits, right / middle drag (or Shift + left drag) pans, the wheel zooms,
//! a click selects, a double click sets the orbit pivot.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use eframe::egui;
use pn_view::{part_color, shapes, Scene, SceneItem, ViewPreset, Viewport};

struct Demo {
    view: Viewport,
    clip_on: bool,
    clip_z: f32,
    volume: [f32; 3],
    frames: Arc<AtomicU64>,
    last_click: String,
    hovered: Option<u32>,
    selftest: Option<SelfTest>,
}

/// Scripted run: synthetic pointer input drives the real widget, and the real window is
/// captured, so orbit / pan / zoom / click / clip can be checked without a person at the mouse.
struct SelfTest {
    dir: std::path::PathBuf,
    frame: u32,
    /// Where the viewport was on screen last frame.
    rect: egui::Rect,
    /// Last synthetic pointer position.
    pointer: egui::Pos2,
    /// When the previous frame started, and the frame-to-frame intervals seen so far (ms).
    last_frame: Option<std::time::Instant>,
    intervals: Vec<f32>,
    /// Time spent inside `Viewport::ui` per frame (ms): input handling, picking, uniform upload.
    widget_ms: Vec<f32>,
}

fn summary(v: &[f32]) -> String {
    if v.is_empty() {
        return "no samples".to_owned();
    }
    let mut s = v.to_vec();
    s.sort_by(f32::total_cmp);
    let avg = s.iter().sum::<f32>() / s.len() as f32;
    format!("avg {:.2} ms, median {:.2} ms, max {:.2} ms over {} frames", avg, s[s.len() / 2], s[s.len() - 1], s.len())
}

impl SelfTest {
    /// Events to inject before the given frame.
    fn events(&mut self, out: &mut Vec<egui::Event>) {
        let c = self.rect.center();
        let none = egui::Modifiers::NONE;
        let button = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: none };
        let f = self.frame;
        let go = |this: &mut Self, pos: egui::Pos2| {
            this.pointer = pos;
            egui::Event::PointerMoved(pos)
        };
        match f {
            // Orbit: left drag from the centre, 120 points right and 40 down.
            10 => out.push(go(self, c)),
            11 => out.push(button(c, egui::PointerButton::Primary, true)),
            12..=31 => {
                let k = (f - 11) as f32;
                out.push(go(self, c + egui::vec2(6.0 * k, 2.0 * k)));
            }
            32 => out.push(button(self.pointer, egui::PointerButton::Primary, false)),
            // Zoom in with the wheel at a point left of the centre.
            40 => out.push(go(self, c + egui::vec2(-120.0, 40.0))),
            41 | 43 | 45 => out.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, 1.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: none,
            }),
            // Click (press and release without moving) at the same place.
            66 => out.push(button(self.pointer, egui::PointerButton::Primary, true)),
            67 => out.push(button(self.pointer, egui::PointerButton::Primary, false)),
            // Pan: right drag, 90 points to the right.
            74 => out.push(button(self.pointer, egui::PointerButton::Secondary, true)),
            75..=83 => {
                let p = self.pointer + egui::vec2(10.0, 0.0);
                out.push(go(self, p));
            }
            84 => out.push(button(self.pointer, egui::PointerButton::Secondary, false)),
            // Click on empty space (top-left corner of the viewport).
            100 => out.push(go(self, self.rect.min + egui::vec2(12.0, 12.0))),
            101 => out.push(button(self.pointer, egui::PointerButton::Primary, true)),
            102 => out.push(button(self.pointer, egui::PointerButton::Primary, false)),
            _ => {}
        }
    }

    fn screenshot(&self, ctx: &egui::Context, name: &str) {
        let path = self.dir.join(name);
        ctx.request_screenshot(move |image| {
            let write = || -> Result<(), Box<dyn std::error::Error>> {
                let file = std::io::BufWriter::new(std::fs::File::create(&path)?);
                let mut enc = png::Encoder::new(file, image.resolution()[0] as u32, image.resolution()[1] as u32);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header()?.write_image_data(image.as_raw())?;
                Ok(())
            };
            match write() {
                Ok(()) => eprintln!("selftest: wrote {}", path.display()),
                Err(e) => eprintln!("selftest: could not write {}: {e}", path.display()),
            }
        });
    }
}

/// 500 instances of five sphere meshes of about 4000 triangles each, on a grid in a
/// 300 mm build volume: roughly two million triangles in total.
fn stress_scene() -> Scene {
    let meshes: Vec<Arc<pn_view::DisplayMesh>> = (0..5).map(|k| Arc::new(shapes::uv_sphere(1.0, 60 + 2 * k, 34))).collect();
    let mut items = Vec::new();
    let (nx, ny, nz) = (10, 10, 5);
    for iz in 0..nz {
        for iy in 0..ny {
            for ix in 0..nx {
                let id = items.len() as u32;
                let r = 9.0 + 4.0 * ((id * 37 % 11) as f32 / 10.0);
                let c = [15.0 + ix as f32 * 30.0, 15.0 + iy as f32 * 30.0, 15.0 + iz as f32 * 30.0 + (r - 13.0)];
                items.push(SceneItem {
                    mesh: (id % 5) as usize,
                    transform: shapes::placement(c, (id * 17 % 360) as f32, [r, r, r]),
                    color: part_color(id as usize),
                    id,
                });
            }
        }
    }
    Scene { meshes, items, build_volume_mm: [300.0, 300.0, 150.0] }
}

impl eframe::App for Demo {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(t) = &mut self.selftest {
            t.events(&mut raw_input.events);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let frames = self.frames.fetch_add(1, Ordering::Relaxed) + 1;

        if let Some(t) = &mut self.selftest {
            // The script is the one place that repaints continuously; the widget never does.
            let ctx = ui.ctx().clone();
            ctx.request_repaint();
            t.frame += 1;
            let now = std::time::Instant::now();
            if let Some(last) = t.last_frame.replace(now) {
                // Skip the first frames (window creation, pipeline warm-up).
                if t.frame > 8 {
                    t.intervals.push(now.duration_since(last).as_secs_f32() * 1e3);
                }
            }
            if t.frame == 120 {
                eprintln!("selftest: frame interval while interacting: {}", summary(&t.intervals));
                eprintln!("selftest: time inside Viewport::ui: {}", summary(&t.widget_ms));
            }
            match t.frame {
                6 => t.screenshot(&ctx, "win_1_initial.png"),
                36 => t.screenshot(&ctx, "win_2_orbit.png"),
                62 => t.screenshot(&ctx, "win_3_zoom.png"),
                70 => t.screenshot(&ctx, "win_4_click.png"),
                88 => t.screenshot(&ctx, "win_5_pan.png"),
                92 => {
                    self.clip_on = true;
                    self.view.set_clip_z(Some(self.clip_z));
                }
                96 => t.screenshot(&ctx, "win_6_clip.png"),
                104 => {
                    self.view.view_preset(ViewPreset::Top);
                }
                108 => t.screenshot(&ctx, "win_7_top.png"),
                120 => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                _ => {}
            }
        }

        egui::Panel::left("controls").resizable(false).exact_size(250.0).show(ui, |ui| {
            ui.add_space(6.0);
            ui.heading("pn-view demo");
            ui.separator();

            ui.label("View");
            ui.horizontal(|ui| {
                for (name, preset) in [("Iso", ViewPreset::Iso), ("Top", ViewPreset::Top), ("Front", ViewPreset::Front), ("Right", ViewPreset::Right)] {
                    if ui.button(name).clicked() {
                        self.view.view_preset(preset);
                    }
                }
            });
            if ui.button("Reset camera").clicked() {
                self.view.reset_camera();
            }
            ui.separator();

            ui.label("Clip height (Z)");
            let mut changed = ui.checkbox(&mut self.clip_on, "Hide everything above").changed();
            changed |= ui
                .add_enabled(self.clip_on, egui::Slider::new(&mut self.clip_z, 0.0..=self.volume[2]).suffix(" mm").fixed_decimals(1))
                .changed();
            if changed {
                self.view.set_clip_z(self.clip_on.then_some(self.clip_z));
            }
            ui.separator();

            ui.label("Selection");
            match self.view.selected() {
                Some(id) => ui.monospace(format!("part {id}")),
                None => ui.weak("nothing selected"),
            };
            match self.hovered {
                Some(id) => ui.weak(format!("pointer over part {id}")),
                None => ui.weak("pointer over nothing"),
            };
            if !self.last_click.is_empty() {
                ui.weak(&self.last_click);
            }
            if ui.button("Clear selection").clicked() {
                self.view.set_selected(None);
            }
            ui.separator();

            ui.label("Scene");
            ui.weak(format!("{} parts, {} triangles", self.view.drawn_items(), self.view.drawn_triangles()));
            ui.weak(format!("frames painted: {frames}"));
            ui.add_space(8.0);
            ui.weak("Left drag: orbit\nRight / middle drag, Shift + left: pan\nWheel: zoom\nClick: select\nDouble click: set orbit pivot");
        });

        egui::CentralPanel::no_frame().show(ui, |ui| {
            if let Some(t) = &mut self.selftest {
                t.rect = ui.max_rect();
            }
            let started = std::time::Instant::now();
            let r = self.view.ui(ui);
            if let Some(t) = &mut self.selftest {
                t.widget_ms.push(started.elapsed().as_secs_f32() * 1e3);
            }
            if let Some(t) = &self.selftest {
                if r.clicked.is_some() || r.hovered != self.hovered {
                    eprintln!("selftest: frame {}: clicked {:?}, hovered {:?}, changed {}", t.frame, r.clicked, r.hovered, r.changed);
                }
            }
            self.hovered = r.hovered;
            if let Some(hit) = r.clicked {
                self.view.set_selected(hit);
                self.last_click = match hit {
                    Some(id) => format!("last click: part {id}"),
                    None => "last click: empty space".to_owned(),
                };
            }
        });
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let stress = args.iter().any(|a| a == "--stress");
    let log_frames = args.iter().any(|a| a == "--log-frames");
    let selftest_dir = args.iter().position(|a| a == "--selftest").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from);

    let mut options = pn_view::recommended_native_options();
    options.viewport = options.viewport.with_title("pn-view demo");

    eframe::run_native(
        "pn-view demo",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            let mut view = Viewport::new(cc).ok_or("pn-view needs eframe's wgpu renderer")?;
            let scene = if stress { stress_scene() } else { shapes::demo_scene() };
            let volume = scene.build_volume_mm;
            let started = std::time::Instant::now();
            view.set_scene(scene);
            eprintln!(
                "scene uploaded in {:.1} ms: {} parts, {} triangles",
                started.elapsed().as_secs_f64() * 1e3,
                view.drawn_items(),
                view.drawn_triangles()
            );
            view.set_selected(Some(10));

            let frames = Arc::new(AtomicU64::new(0));
            if log_frames {
                // A plain thread that only reads a counter: it never wakes the UI.
                let frames = Arc::clone(&frames);
                std::thread::spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    eprintln!("frames painted so far: {}", frames.load(Ordering::Relaxed));
                });
            }
            Ok(Box::new(Demo {
                view,
                clip_on: false,
                clip_z: volume[2] * 0.5,
                volume,
                frames,
                last_click: String::new(),
                hovered: None,
                selftest: selftest_dir.map(|dir| {
                    let _ = std::fs::create_dir_all(&dir);
                    SelfTest {
                        dir,
                        frame: 0,
                        rect: egui::Rect::NOTHING,
                        pointer: egui::Pos2::ZERO,
                        last_frame: None,
                        intervals: Vec::new(),
                        widget_ms: Vec::new(),
                    }
                }),
            }))
        }),
    )
}
