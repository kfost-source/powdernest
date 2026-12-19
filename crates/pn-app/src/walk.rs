//! `PowderNest.exe --walkthrough DIR`: walks the whole workflow as a
//! first-time user would (random parts, settings, nest, review, approve,
//! export) and saves a screenshot of each state to DIR, then closes. Used by
//! the usability review; it drives the same methods the buttons call.

use crate::app::App;
use eframe::egui;
use std::path::PathBuf;

pub struct Walk {
    dir: PathBuf,
    stage: u32,
    frames: u32,
}

impl Walk {
    pub fn new(dir: PathBuf) -> Walk {
        let _ = std::fs::create_dir_all(&dir);
        Walk { dir, stage: 0, frames: 0 }
    }

    fn shot(&self, ctx: &egui::Context, name: &str) {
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
            if let Err(e) = write() {
                eprintln!("walkthrough: could not write {}: {e}", path.display());
            }
        });
    }

    fn next(&mut self) {
        self.stage += 1;
        self.frames = 0;
    }

    pub fn step(&mut self, app: &mut App, ctx: &egui::Context) {
        ctx.request_repaint();
        self.frames += 1;
        let f = self.frames;
        match self.stage {
            // launch, empty
            0 => {
                if f == 2 {
                    app.params.build_volume_mm = [100.0, 100.0, 100.0];
                    app.params.voxel_size_um = 100;
                    app.params.time_budget_s = 60.0;
                }
                if f == 12 {
                    self.shot(ctx, "01-launch.png");
                }
                if f > 16 {
                    self.next();
                }
            }
            // the random parts dialog
            1 => {
                if f == 1 {
                    app.random.open = true;
                    app.random.count = 70;
                }
                if f == 10 {
                    self.shot(ctx, "02-random-dialog.png");
                }
                if f > 14 {
                    app.random.open = false;
                    app.start_generate();
                    self.next();
                }
            }
            // parts loaded
            2 => {
                if app.busy_other.is_none() && !app.job.parts.is_empty() && f > 10 {
                    self.shot(ctx, "03-parts-loaded.png");
                    self.next();
                }
            }
            // advanced settings and a validation message
            3 => {
                if f == 3 {
                    app.advanced_open = true;
                }
                if f == 14 {
                    self.shot(ctx, "04-advanced.png");
                }
                if f == 18 {
                    app.params.voxel_size_um = 5;
                    app.params.wall_margin_voxels = 900;
                }
                if f == 28 {
                    self.shot(ctx, "05-validation.png");
                }
                if f == 32 {
                    app.params.voxel_size_um = 100;
                    app.params.wall_margin_voxels = 0;
                    app.advanced_open = false;
                }
                if f > 40 {
                    app.start_nest();
                    self.next();
                }
            }
            // nesting in progress, then the result
            4 => {
                if f == 60 && app.busy_nest {
                    self.shot(ctx, "06-nesting.png");
                }
                if !app.busy_nest && app.outcome.is_some() && f > 70 {
                    self.next();
                }
                if !app.busy_nest && app.outcome.is_none() && f > 600 {
                    self.shot(ctx, "06-nest-failed.png");
                    self.stage = 99;
                }
            }
            5 => {
                if f == 12 {
                    self.shot(ctx, "07-result.png");
                }
                if f == 16 {
                    if let Some(v) = app.view.as_mut() {
                        v.set_selected(Some(3));
                    }
                }
                if f == 26 {
                    self.shot(ctx, "08-selected.png");
                }
                if f == 30 {
                    if let Some(v) = app.view.as_mut() {
                        v.set_selected(None);
                        let h = app.outcome.as_ref().map(|o| o.metrics.build_height_mm as f32).unwrap_or(10.0);
                        app.clip_on = true;
                        app.clip_z = h * 0.45;
                        v.set_clip_z(Some(app.clip_z));
                    }
                }
                if f == 40 {
                    self.shot(ctx, "09-z-cut.png");
                }
                if f == 44 {
                    if let Some(v) = app.view.as_mut() {
                        v.view_preset(pn_view::ViewPreset::Top);
                    }
                }
                if f == 54 {
                    self.shot(ctx, "10-top-view-cut.png");
                }
                if f == 58 {
                    if let Some(v) = app.view.as_mut() {
                        v.view_preset(pn_view::ViewPreset::Iso);
                        app.clip_on = false;
                        v.set_clip_z(None);
                    }
                    app.approved = true;
                }
                if f == 68 {
                    self.shot(ctx, "11-approved.png");
                    app.start_export(self.dir.join("export"));
                    self.next();
                }
            }
            6 => {
                if app.busy_other.is_none() && f > 20 {
                    self.shot(ctx, "12-exported.png");
                    self.next();
                }
            }
            // the self-test window
            7 => {
                if f == 4 {
                    app.busy_other = Some("Running the self-test…");
                    app.worker.selftest();
                }
                if f > 10 && app.selftest_open {
                    self.next();
                }
            }
            8 => {
                if f == 10 {
                    self.shot(ctx, "13-selftest.png");
                }
                if f > 20 {
                    self.stage = 99;
                    self.frames = 0;
                }
            }
            _ => {
                if f > 10 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
}
