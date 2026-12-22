//! The application window: one side panel (parts, settings, the workflow),
//! the 3D view, and a compact results panel.

use crate::store::{self, Settings};
use crate::theme::*;
use crate::walk::Walk;
use crate::worker::{Msg, Worker};
use eframe::egui::{self, Color32, RichText};
use pn_engine::pipeline::{PackerKind, Progress};
use pn_engine::selftest::SelfTestReport;
use pn_engine::NestOutcome;
use pn_gen::{GenSpec, Preset, SizeRange};
use pn_model::{FieldError, Job, Params, PrinterProfile, RotationMode};
use pn_view::{ViewPreset, Viewport};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

pub struct RandomDialog {
    pub open: bool,
    pub preset: Preset,
    pub count: usize,
    pub use_fill: bool,
    pub fill_percent: f64,
    /// 0 = preset default, 1 = absolute mm, 2 = relative to the build volume
    pub size_mode: usize,
    pub size_min: f64,
    pub size_max: f64,
}

pub struct App {
    pub profile: PrinterProfile,
    pub params: Params,
    pub packer: PackerKind,
    pub units: pn_io::Unit,
    pub job: Job,
    pub view: Option<Viewport>,
    pub worker: Worker,
    pub busy_nest: bool,
    pub busy_other: Option<&'static str>,
    pub progress: Option<Progress>,
    pub outcome: Option<NestOutcome>,
    /// Signature of the inputs the current outcome was nested from.
    pub nested_sig: Option<String>,
    pub approved: bool,
    pub simplified: bool,
    pub clip_on: bool,
    pub clip_z: f32,
    pub notices: Vec<(Level, String)>,
    pub random: RandomDialog,
    pub advanced_open: bool,
    pub selftest: Option<SelfTestReport>,
    pub selftest_open: bool,
    pub exported: Option<String>,
    pub last_dir: Option<String>,
    pub walk: Option<Walk>,
    /// `--demo`: generate a random job and nest it once at start-up.
    pub auto_nest: bool,
    shown_volume: [f32; 3],
    saved_sig: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Check,
    Cross,
    Warn,
    Info,
}

/// Paint an icon into `rect`. Icons are drawn, not typed, so they never
/// depend on which glyphs a font happens to have.
fn paint_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: Color32) {
    let p = |x: f32, y: f32| rect.min + egui::vec2(x * rect.width(), y * rect.height());
    let s = egui::Stroke::new((rect.width() / 8.0).max(1.6), color);
    match icon {
        Icon::Check => {
            painter.line_segment([p(0.16, 0.55), p(0.40, 0.80)], s);
            painter.line_segment([p(0.40, 0.80), p(0.86, 0.22)], s);
        }
        Icon::Cross => {
            painter.line_segment([p(0.22, 0.22), p(0.78, 0.78)], s);
            painter.line_segment([p(0.78, 0.22), p(0.22, 0.78)], s);
        }
        Icon::Warn => {
            let t = egui::Stroke::new(1.5, color);
            painter.line_segment([p(0.5, 0.10), p(0.95, 0.88)], t);
            painter.line_segment([p(0.95, 0.88), p(0.05, 0.88)], t);
            painter.line_segment([p(0.05, 0.88), p(0.5, 0.10)], t);
            painter.line_segment([p(0.5, 0.38), p(0.5, 0.62)], t);
            painter.circle_filled(p(0.5, 0.74), 1.1, color);
        }
        Icon::Info => {
            painter.circle_stroke(rect.center(), rect.width() * 0.44, egui::Stroke::new(1.5, color));
            painter.circle_filled(p(0.5, 0.30), 1.2, color);
            painter.line_segment([p(0.5, 0.44), p(0.5, 0.74)], egui::Stroke::new(1.6, color));
        }
    }
}

fn icon(ui: &mut egui::Ui, icon: Icon, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
    paint_icon(ui.painter(), rect, icon, color);
}

/// An icon followed by text: status is never shown by colour alone.
fn status(ui: &mut egui::Ui, which: Icon, color: Color32, text: RichText) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        icon(ui, which, color);
        ui.add(egui::Label::new(text).wrap());
    });
}

fn step_header(ui: &mut egui::Ui, n: u32, title: &str, done: bool, active: bool) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
        let fill = if active { ACCENT } else { RAISED };
        ui.painter().circle_filled(rect.center(), 11.0, fill);
        let ink = if active { Color32::from_rgb(0x08, 0x14, 0x28) } else { TEXT };
        if done {
            paint_icon(ui.painter(), rect.shrink(5.0), Icon::Check, if active { ink } else { OK });
        } else {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, n.to_string(), egui::FontId::proportional(13.0), ink);
        }
        ui.label(RichText::new(title).size(15.5).strong().color(if active { TEXT } else { TEXT_DIM }));
    });
    ui.add_space(2.0);
}

fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool, primary: bool, width: f32) -> egui::Response {
    let mut b = egui::Button::new(RichText::new(text).size(15.0).color(if primary && enabled { Color32::from_rgb(0x06, 0x12, 0x26) } else { TEXT }).strong());
    if primary && enabled {
        b = b.fill(ACCENT);
    }
    ui.add_enabled_ui(enabled, |ui| ui.add_sized([width, 34.0], b)).inner
}

fn field_errors(ui: &mut egui::Ui, errors: &[FieldError], field: &str) {
    for e in errors.iter().filter(|e| e.field == field) {
        status(ui, Icon::Warn, BAD, RichText::new(&e.message).color(BAD).size(12.5));
    }
}

fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text).color(TEXT_DIM).size(12.5)
}

/// `full` where it fits in what is left of the row, else `short` with `full`
/// on hover (cut with an ellipsis if even that is too wide).
fn fitted(ui: &mut egui::Ui, full: String, short: String) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = ui.painter().layout_no_wrap(full.clone(), font, TEXT_DIM).size().x;
    if width <= ui.available_width() {
        ui.label(full);
    } else {
        ui.add(egui::Label::new(short).truncate().show_tooltip_when_elided(false)).on_hover_text(full);
    }
}

fn kv_status(ui: &mut egui::Ui, k: &str, ok: bool, good: [&str; 2], bad: [&str; 2]) {
    ui.label(RichText::new(k).color(TEXT_DIM));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        icon(ui, if ok { Icon::Check } else { Icon::Cross }, if ok { OK } else { BAD });
        let [full, short] = if ok { good } else { bad };
        fitted(ui, full.to_string(), short.to_string());
    });
    ui.end_row();
}

fn kv(ui: &mut egui::Ui, k: &str, v: impl Into<String>) {
    let v = v.into();
    kv_short(ui, k, v.clone(), v);
}

fn kv_short(ui: &mut egui::Ui, k: &str, full: impl Into<String>, short: impl Into<String>) {
    ui.label(RichText::new(k).color(TEXT_DIM));
    fitted(ui, full.into(), short.into());
    ui.end_row();
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, walkthrough: Option<PathBuf>, demo: bool) -> App {
        let profile = PrinterProfile::builtin();
        let settings = if walkthrough.is_some() { Settings::default() } else { store::load() };
        let mut params = Params::from_profile(&profile);
        if let Some(p) = settings.params {
            if p.validate(&profile).is_empty() {
                params = p;
                // Not editable here, so always those of this version.
                params.tuning = Default::default();
            }
        }
        let mut view = Viewport::new(cc);
        if let Some(v) = view.as_mut() {
            let b = params.build_volume_mm;
            v.clear_scene_keep_volume([b[0] as f32, b[1] as f32, b[2] as f32]);
            v.reset_camera();
        }
        store::log(&format!("start version={}", pn_model::VERSION));
        App {
            profile,
            params,
            packer: PackerKind::TrueShape,
            units: settings.units.as_deref().and_then(pn_io::Unit::parse).unwrap_or(pn_io::Unit::Mm),
            job: Job::default(),
            view,
            worker: Worker::new(cc.egui_ctx.clone()),
            busy_nest: false,
            busy_other: None,
            progress: None,
            outcome: None,
            nested_sig: None,
            approved: false,
            simplified: false,
            clip_on: false,
            clip_z: 0.0,
            notices: Vec::new(),
            random: RandomDialog { open: false, preset: Preset::Mixed, count: 60, use_fill: false, fill_percent: 8.0, size_mode: 0, size_min: 5.0, size_max: 30.0 },
            advanced_open: false,
            selftest: None,
            selftest_open: false,
            exported: None,
            last_dir: settings.last_dir,
            walk: walkthrough.map(Walk::new),
            auto_nest: demo,
            shown_volume: [0.0; 3],
            saved_sig: String::new(),
        }
    }

    fn signature(&self) -> String {
        let parts: Vec<String> = self.job.parts.iter().map(|p| format!("{}:{}:{}", p.mesh_hash, p.quantity, p.priority)).collect();
        format!("{}|{:?}|{}", serde_json::to_string(&self.params).unwrap_or_default(), self.packer, parts.join(","))
    }

    pub fn stale(&self) -> bool {
        self.outcome.is_some() && self.nested_sig.as_deref() != Some(self.signature().as_str())
    }

    pub fn notice(&mut self, level: Level, text: impl Into<String>) {
        let text = text.into();
        store::log(&format!("notice {}", text.replace('\n', " ")));
        self.notices.push((level, text));
        if self.notices.len() > 4 {
            self.notices.remove(0);
        }
    }

    pub fn start_generate(&mut self) {
        let r = &self.random;
        let mut spec = GenSpec::new(self.params.seed, r.preset, r.count, self.params.build_volume_mm);
        if r.use_fill {
            spec.target_fill = Some(r.fill_percent / 100.0);
        }
        spec.size = match r.size_mode {
            1 => Some(SizeRange::AbsoluteMm { min: r.size_min, max: r.size_max }),
            2 => Some(SizeRange::RelativeToBuild { min: r.size_min / 100.0, max: r.size_max / 100.0 }),
            _ => None,
        };
        self.busy_other = Some("Generating random parts…");
        self.worker.generate(spec);
    }

    pub fn start_nest(&mut self) {
        if self.busy_nest || self.job.parts.is_empty() || !self.params.validate(&self.profile).is_empty() {
            return;
        }
        self.busy_nest = true;
        self.progress = None;
        self.approved = false;
        self.exported = None;
        self.nested_sig = Some(self.signature());
        store::log(&format!("nest parts={} instances={} packer={}", self.job.parts.len(), self.job.instance_count(), self.packer.as_str()));
        self.worker.nest(self.job.clone(), self.params.clone(), self.profile.clone(), self.packer);
    }

    pub fn start_export(&mut self, dir: PathBuf) {
        let Some(out) = self.outcome.clone() else { return };
        if !(out.verify.pass && self.approved && !self.stale()) {
            return;
        }
        self.last_dir = Some(dir.display().to_string());
        self.busy_other = Some("Exporting…");
        self.worker.export(dir, "powdernest-job".into(), self.job.clone(), out, self.profile.clone());
    }

    fn drain(&mut self) {
        while let Ok(msg) = self.worker.rx.try_recv() {
            match msg {
                Msg::Progress(p) => self.progress = Some(p),
                Msg::Nested(res) => {
                    self.busy_nest = false;
                    match *res {
                        Ok((out, scene, simplified)) => {
                            store::log(&format!(
                                "nested placed={}/{} height_mm={:.3} density={:.4} verifier={} seconds={:.2}",
                                out.metrics.parts_placed, out.metrics.parts_requested, out.metrics.build_height_mm, out.metrics.packing_density, out.verify.pass, out.metrics.seconds.total
                            ));
                            for w in &out.warnings {
                                self.notice(Level::Warn, w.clone());
                            }
                            self.clip_z = out.metrics.build_height_mm as f32;
                            self.clip_on = false;
                            self.simplified = simplified;
                            if let Some(v) = self.view.as_mut() {
                                v.set_scene(scene);
                                v.set_selected(None);
                                v.set_clip_z(None);
                            }
                            self.outcome = Some(out);
                        }
                        Err(e) => {
                            self.nested_sig = None;
                            self.notice(Level::Error, format!("Nesting did not run: {e}"));
                        }
                    }
                }
                Msg::Imported(list) => {
                    self.busy_other = None;
                    for r in list {
                        match r {
                            Ok(p) => {
                                if let Some(s) = p.report.summary() {
                                    self.notice(Level::Info, format!("{}: repaired on import ({s}).", p.name));
                                }
                                self.job.parts.push(p);
                            }
                            Err(e) => self.notice(Level::Error, e),
                        }
                    }
                }
                Msg::Generated(job, notes) => {
                    self.busy_other = None;
                    for n in notes {
                        self.notice(Level::Warn, format!("A generated part was rejected by import: {n}"));
                    }
                    self.job.parts.extend(job.parts);
                    if self.auto_nest {
                        self.auto_nest = false;
                        self.start_nest();
                    }
                }
                Msg::SelfTest(rep) => {
                    self.busy_other = None;
                    store::log(&format!("selftest pass={} seconds={:.1}", rep.pass, rep.seconds));
                    self.selftest = Some(rep);
                    self.selftest_open = true;
                }
                Msg::Exported(res) => {
                    self.busy_other = None;
                    match res {
                        Ok(path) => {
                            store::log(&format!("exported {path}"));
                            self.exported = Some(path);
                        }
                        Err(e) => self.notice(Level::Error, format!("Export failed: {e}")),
                    }
                }
            }
        }
    }

    fn save_settings_if_changed(&mut self) {
        if self.walk.is_some() {
            return;
        }
        let sig = format!("{}|{}|{:?}", serde_json::to_string(&self.params).unwrap_or_default(), self.units.as_str(), self.last_dir);
        if sig != self.saved_sig {
            self.saved_sig = sig;
            store::save(&Settings { params: Some(self.params.clone()), last_dir: self.last_dir.clone(), units: Some(self.units.as_str().to_string()) });
        }
    }

    // ------------------------------------------------------------- side panel

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        let errors = self.params.validate(&self.profile);
        let has_parts = !self.job.parts.is_empty();
        let stale = self.stale();
        let have_result = self.outcome.is_some() && !stale;
        let pass = self.outcome.as_ref().map(|o| o.verify.pass).unwrap_or(false);
        let width = ui.available_width();

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("PowderNest").size(20.0).strong());
            ui.label(dim(format!("v{}", pn_model::VERSION)));
        });
        ui.label(dim(&self.profile.name));
        ui.separator();

        // ---- 1 Parts ----------------------------------------------------
        step_header(ui, 1, "Parts", has_parts, !has_parts);
        let busy = self.busy_nest || self.busy_other.is_some();
        ui.horizontal(|ui| {
            if primary_button(ui, "Add files…", !busy, !has_parts, (width - 8.0) * 0.5).on_hover_text("STL, 3MF or OBJ").clicked() {
                let mut dlg = rfd::FileDialog::new().add_filter("3D models", &["stl", "3mf", "obj"]).set_title("Add parts");
                if let Some(d) = &self.last_dir {
                    dlg = dlg.set_directory(d);
                }
                if let Some(files) = dlg.pick_files() {
                    if let Some(parent) = files.first().and_then(|f| f.parent()) {
                        self.last_dir = Some(parent.display().to_string());
                    }
                    self.busy_other = Some("Importing…");
                    self.worker.import(files, self.units);
                }
            }
            if primary_button(ui, "Random parts…", !busy, false, (width - 8.0) * 0.5).on_hover_text("Generate example parts to try a build").clicked() {
                self.random.open = true;
            }
        });
        if let Some(what) = self.busy_other {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(dim(what));
            });
        }
        if has_parts {
            let mut remove: Option<usize> = None;
            let vnm = self.params.grid().voxel_nm.max(1);
            let _ = vnm;
            let row_w = width - 14.0;
            let name_w = (row_w - 62.0 - 58.0 - 22.0 - 24.0).max(80.0);
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(egui::vec2(name_w, 16.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(name_w);
                    ui.label(dim("Part"));
                });
                ui.allocate_ui_with_layout(egui::vec2(62.0, 16.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(54.0);
                    ui.label(dim("Copies"));
                });
                ui.label(dim("Priority"));
            });
            egui::ScrollArea::vertical().id_salt("parts").max_height(236.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.spacing_mut().interact_size.y = 22.0;
                for (i, p) in self.job.parts.iter_mut().enumerate() {
                    let e = p.mesh.extent();
                    let size = format!("{:.1} × {:.1} × {:.1} mm", e[0] as f64 / 1e6, e[1] as f64 / 1e6, e[2] as f64 / 1e6);
                    let tip = match p.report.summary() {
                        Some(s) => format!("{}\n{}\nRepaired on import: {}", p.name, size, s),
                        None => format!("{}\n{}", p.name, size),
                    };
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(egui::vec2(name_w, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.set_min_width(name_w);
                            ui.set_max_width(name_w);
                            ui.add(egui::Label::new(p.name.as_str()).truncate()).on_hover_text(tip);
                        });
                        ui.add_enabled_ui(!busy, |ui| ui.add_sized([54.0, 22.0], egui::DragValue::new(&mut p.quantity).range(1..=9999).speed(0.1))).inner.on_hover_text("Number of copies to nest");
                        ui.add_enabled_ui(!busy, |ui| ui.add_sized([50.0, 22.0], egui::DragValue::new(&mut p.priority).range(-99..=99).speed(0.05))).inner.on_hover_text("Higher priority parts are placed first when not everything fits");
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), if busy { egui::Sense::hover() } else { egui::Sense::click() });
                        paint_icon(ui.painter(), rect.shrink(5.0), Icon::Cross, if resp.hovered() { TEXT } else { TEXT_DIM });
                        if resp.on_hover_text("Remove this part").clicked() {
                            remove = Some(i);
                        }
                    });
                }
            });
            if let Some(i) = remove {
                self.job.parts.remove(i);
            }
            ui.horizontal(|ui| {
                ui.label(dim(format!("{} parts, {} instances", self.job.parts.len(), self.job.instance_count())));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(!busy, egui::Button::new("Clear all").frame(false)).clicked() {
                        self.job.parts.clear();
                    }
                });
            });
        } else {
            ui.label(dim("No parts yet. Add model files, or generate random parts to try the system."));
        }

        // ---- 2 Settings ---------------------------------------------------
        step_header(ui, 2, "Settings", false, false);
        let grid = self.params.grid();
        egui::Grid::new("settings").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Voxel size");
            let vr = &self.profile.voxel_size_um;
            ui.add_enabled(!self.busy_nest, egui::DragValue::new(&mut self.params.voxel_size_um).range(1..=1000).speed(0.2).suffix(" µm"))
                .on_hover_text(format!("{} to {} µm for this printer", vr.min, vr.max));
            ui.end_row();
        });
        field_errors(ui, &errors, "voxel_size_um");
        egui::Grid::new("settings2").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Build volume");
            ui.horizontal(|ui| {
                for (a, name) in ["X", "Y", "Z"].iter().enumerate() {
                    ui.label(dim(*name));
                    ui.add_enabled(!self.busy_nest, egui::DragValue::new(&mut self.params.build_volume_mm[a]).range(0.0..=5000.0).speed(0.5).max_decimals(2));
                }
                ui.label(dim("mm"));
            });
            ui.end_row();
        });
        field_errors(ui, &errors, "build_volume_mm");
        if errors.iter().all(|e| e.field != "voxel_size_um" && e.field != "build_volume_mm") {
            let rem: Vec<String> = (0..3).filter(|a| grid.remainder_nm[*a] > 0).map(|a| format!("{:.3} mm on {}", grid.remainder_nm[a] as f64 / 1e6, ["X", "Y", "Z"][a])).collect();
            let mut line = format!("{} × {} × {} voxels", grid.dims[0], grid.dims[1], grid.dims[2]);
            if !rem.is_empty() {
                line.push_str(&format!("; unusable remainder {}", rem.join(", ")));
            }
            ui.label(dim(line));
        }
        egui::Grid::new("gaps").num_columns(3).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Linear gap");
            ui.add_enabled(!self.busy_nest, egui::DragValue::new(&mut self.params.gap_linear_voxels).range(0..=100000).speed(0.2).suffix(" voxels"));
            ui.label(dim(format!("= {:.3} mm", self.params.gap_mm(self.params.gap_linear_voxels))));
            ui.end_row();
            ui.label("Diagonal gap");
            ui.add_enabled(!self.busy_nest, egui::DragValue::new(&mut self.params.gap_diagonal_voxels).range(0..=100000).speed(0.2).suffix(" voxels"));
            ui.label(dim(format!("= {:.3} mm", self.params.gap_mm(self.params.gap_diagonal_voxels))));
            ui.end_row();
        });
        field_errors(ui, &errors, "gap_linear_voxels");
        field_errors(ui, &errors, "gap_diagonal_voxels");

        let adv = egui::CollapsingHeader::new(RichText::new("Advanced").color(TEXT_DIM)).id_salt("advanced").open(self.walk.as_ref().map(|_| self.advanced_open)).show(ui, |ui| {
            egui::Grid::new("adv").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                let en = !self.busy_nest;
                ui.label("Wall margin");
                ui.horizontal(|ui| {
                    ui.add_enabled(en, egui::DragValue::new(&mut self.params.wall_margin_voxels).range(0..=100000).speed(0.2).suffix(" voxels"));
                    ui.label(dim(format!("= {:.3} mm", self.params.gap_mm(self.params.wall_margin_voxels))));
                });
                ui.end_row();
                ui.label("Rotations");
                egui::ComboBox::from_id_salt("rot")
                    .selected_text(match self.params.rotation_mode {
                        RotationMode::None => "None",
                        RotationMode::Ortho24 => "90° steps (24)",
                        RotationMode::Fine45 => "45° steps (slower)",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.params.rotation_mode, RotationMode::None, "None");
                        ui.selectable_value(&mut self.params.rotation_mode, RotationMode::Ortho24, "90° steps (24)");
                        ui.selectable_value(&mut self.params.rotation_mode, RotationMode::Fine45, "45° steps (slower)");
                    });
                ui.end_row();
                ui.label("Concavities");
                ui.add_enabled(en, egui::Checkbox::new(&mut self.params.nest_in_concavities, "Nest parts inside them"));
                ui.end_row();
                ui.label("Packer");
                egui::ComboBox::from_id_salt("packer")
                    .selected_text(if self.packer == PackerKind::TrueShape { "True shape" } else { "Bounding box (baseline)" })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.packer, PackerKind::TrueShape, "True shape");
                        ui.selectable_value(&mut self.packer, PackerKind::BoundingBox, "Bounding box (baseline)");
                    });
                ui.end_row();
                ui.label("Objective");
                ui.label("Minimum build height");
                ui.end_row();
                ui.label("Time budget");
                ui.add_enabled(en, egui::DragValue::new(&mut self.params.time_budget_s).range(1.0..=86400.0).speed(1.0).suffix(" s")).on_hover_text("An upper limit. The search stops sooner once it has converged.");
                ui.end_row();
                let sys = pn_engine::pipeline::system();
                ui.label("Memory budget");
                let mut auto = self.params.memory_budget_gb.is_none();
                let default_gb = pn_sys::default_memory_budget_bytes(sys) as f64 / (1u64 << 30) as f64;
                ui.horizontal(|ui| {
                    if ui.add_enabled(en, egui::Checkbox::new(&mut auto, format!("Auto ({default_gb:.1} GB)"))).on_hover_text("Automatic is half of the installed memory").changed() {
                        self.params.memory_budget_gb = if auto { None } else { Some((default_gb * 10.0).round() / 10.0) };
                    }
                    if let Some(gb) = self.params.memory_budget_gb.as_mut() {
                        ui.add_enabled(en, egui::DragValue::new(gb).range(0.25..=1024.0).speed(0.05).suffix(" GB").max_decimals(1));
                    }
                });
                ui.end_row();
                ui.label("Threads");
                let mut auto_t = self.params.threads.is_none();
                let default_t = pn_sys::default_threads(sys) as u32;
                ui.horizontal(|ui| {
                    if ui.add_enabled(en, egui::Checkbox::new(&mut auto_t, format!("Auto ({default_t})"))).on_hover_text("Automatic is the number of performance cores").changed() {
                        self.params.threads = if auto_t { None } else { Some(default_t) };
                    }
                    if let Some(t) = self.params.threads.as_mut() {
                        ui.add_enabled(en, egui::DragValue::new(t).range(1..=sys.cpu.logical.max(1) as u32).speed(0.05));
                    }
                });
                ui.end_row();
                ui.label("Seed");
                ui.add_enabled(en, egui::DragValue::new(&mut self.params.seed).speed(0.1)).on_hover_text("The same parts, settings and seed give the same layout");
                ui.end_row();
                ui.label("File units");
                egui::ComboBox::from_id_salt("units").selected_text(self.units.as_str()).show_ui(ui, |ui| {
                    for u in [pn_io::Unit::Mm, pn_io::Unit::Cm, pn_io::Unit::M, pn_io::Unit::Inch, pn_io::Unit::Um] {
                        ui.selectable_value(&mut self.units, u, u.as_str());
                    }
                }).response.on_hover_text("Units of STL and OBJ files, which do not say");
                ui.end_row();
            });
            for f in ["wall_margin_voxels", "time_budget_s", "memory_budget_gb", "threads"] {
                field_errors(ui, &errors, f);
            }
        });
        if self.walk.is_none() {
            self.advanced_open = adv.openness > 0.5;
        }

        // ---- 3 Nest -------------------------------------------------------
        let nest_active = has_parts && !have_result;
        step_header(ui, 3, "Nest", have_result, nest_active);
        if self.busy_nest {
            let p = self.progress.clone();
            let frac = p.as_ref().map(|p| p.fraction).unwrap_or(0.0);
            ui.add(egui::ProgressBar::new(frac).desired_width(width).desired_height(8.0));
            if let Some(p) = &p {
                ui.label(format!("{} · {:.0} s", p.message, p.elapsed_s));
                ui.label(dim(format!("Best so far: {} of {} placed · height {:.2} mm · density {:.1}%", p.placed, p.requested, p.height_mm, p.density * 100.0)));
            } else {
                ui.label(dim("Starting…"));
            }
            if primary_button(ui, "Cancel", true, false, width).on_hover_text("Stop and keep the best layout found so far").clicked() {
                self.worker.cancel();
            }
        } else {
            let can = has_parts && errors.is_empty() && self.busy_other.is_none();
            let label = if have_result { "Nest again" } else { "Nest" };
            if primary_button(ui, label, can, nest_active, width).clicked() {
                self.start_nest();
            }
            if !has_parts {
                ui.label(dim("Add parts first."));
            } else if !errors.is_empty() {
                status(ui, Icon::Warn, BAD, RichText::new("Fix the settings marked above before nesting.").color(BAD).size(12.5));
            } else if stale {
                status(ui, Icon::Warn, WARN, RichText::new("Parts or settings changed since this layout was nested. Nest again to update it.").color(WARN).size(12.5));
            }
        }

        // ---- 4 Review and export ----------------------------------------------
        let review_active = have_result && !self.busy_nest;
        step_header(ui, 4, "Review and export", self.exported.is_some(), review_active);
        if let (Some(out), true) = (&self.outcome, have_result) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                icon(ui, if pass { Icon::Check } else { Icon::Cross }, if pass { OK } else { BAD });
                ui.label(RichText::new(if pass { "Verifier PASS" } else { "Verifier FAIL" }).color(if pass { OK } else { BAD }).strong());
                ui.label(dim(format!("  {} of {} placed", out.metrics.parts_placed, out.metrics.parts_requested)));
            });
            let mut approved = self.approved;
            ui.add_enabled(pass && !self.busy_nest, egui::Checkbox::new(&mut approved, "I have reviewed the preview and approve this build"));
            self.approved = approved && pass;
            let can_export = pass && self.approved && !self.busy_nest && self.busy_other.is_none();
            if primary_button(ui, "Export…", can_export, can_export, width).on_disabled_hover_text(if pass { "Approve the build first" } else { "Only a verified layout can be exported" }).clicked() {
                let mut dlg = rfd::FileDialog::new().set_title("Choose a folder for the manifest and 3MF");
                if let Some(d) = &self.last_dir {
                    dlg = dlg.set_directory(d);
                }
                if let Some(dir) = dlg.pick_folder() {
                    self.start_export(dir);
                }
            }
            if let Some(path) = &self.exported {
                status(ui, Icon::Check, OK, RichText::new("Exported").color(OK));
                ui.add(egui::Label::new(dim(path.clone())).wrap());
            }
        } else {
            ui.label(dim("Nest to see the build here. Export unlocks once the verifier has passed and you have approved the preview."));
        }

        ui.add_space(10.0);
        ui.separator();
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new("Run self-test").frame(false)).on_hover_text("Nests and verifies a small built-in job (under a minute)").clicked() {
                self.busy_other = Some("Running the self-test…");
                self.worker.selftest();
            }
            if self.selftest.is_some() && ui.add(egui::Button::new("Last result").frame(false)).clicked() {
                self.selftest_open = true;
            }
        });
    }

    // ---------------------------------------------------------- results panel

    fn results_panel(&mut self, ui: &mut egui::Ui) {
        let Some(out) = self.outcome.clone() else {
            ui.add_space(10.0);
            ui.label(dim("Results appear here after nesting: placement, build height, density, gaps, verifier result, timings and energy."));
            return;
        };
        let m = &out.metrics;
        let stale = self.stale();
        let selected = self.view.as_ref().and_then(|v| v.selected());
        ui.add_space(4.0);
        ui.columns(4, |cols| {
            // 1: layout
            let ui = &mut cols[0];
            ui.label(RichText::new("Layout").strong());
            // The longest label would leave too little room for the values.
            let narrow = ui.available_width() < 230.0;
            egui::Grid::new("r1").num_columns(2).spacing([12.0, 3.0]).show(ui, |ui| {
                kv(ui, "Parts placed", format!("{} of {}", m.parts_placed, m.parts_requested));
                kv_short(ui, "Build height", format!("{:.2} mm ({} voxels)", m.build_height_mm, m.build_height_voxels), format!("{:.2} mm", m.build_height_mm));
                kv(ui, "Packing density", format!("{:.1}%", m.packing_density * 100.0));
                kv(ui, if narrow { "Utilization" } else { "Volume utilization" }, format!("{:.1}%", m.volume_utilization * 100.0));
                let (full, short) = if out.packer == PackerKind::TrueShape { ("True shape", "True shape") } else { ("Bounding box (baseline)", "Baseline") };
                kv_short(ui, "Packer", full, short);
            });
            if stale {
                status(ui, Icon::Warn, WARN, RichText::new("Out of date: nest again").color(WARN));
            }
            // 2: verifier and gaps
            let ui = &mut cols[1];
            ui.horizontal(|ui| {
                ui.label(RichText::new("Verifier").strong());
                ui.spacing_mut().item_spacing.x = 5.0;
                let ok = out.verify.pass;
                icon(ui, if ok { Icon::Check } else { Icon::Cross }, if ok { OK } else { BAD });
                ui.label(RichText::new(if ok { "PASS" } else { "FAIL" }).color(if ok { OK } else { BAD }).strong());
            });
            let gap = |ui: &mut egui::Ui, k: &str, v: Option<u32>, req: u32| match v {
                Some(g) => {
                    let mm = out.params.gap_mm(g);
                    kv_short(ui, k, format!("{g} voxels ({mm:.3} mm); {req} requested"), format!("{mm:.3} mm"));
                }
                None => {
                    let g = req + m.gap_search_extra;
                    kv_short(ui, k, format!("over {g} voxels; {req} requested"), format!("over {g} vx"));
                }
            };
            egui::Grid::new("r2").num_columns(2).spacing([12.0, 3.0]).show(ui, |ui| {
                kv_status(ui, "Containment", out.verify.containment_ok, ["inside the volume", "inside"], ["outside the volume", "outside"]);
                kv_status(ui, "Spacing", out.verify.spacing_ok, ["kept at print resolution", "kept"], ["violated", "violated"]);
                kv_status(ui, "Removability", out.verify.removability_ok, ["every part comes out", "all parts"], ["not certified", "failed"]);
                gap(ui, "Linear gap", m.min_gap_linear, m.gap_linear_requested);
                gap(ui, "Diagonal gap", m.min_gap_diagonal, m.gap_diagonal_requested);
            });
            for v in out.verify.violations.iter().take(2) {
                status(ui, Icon::Cross, BAD, RichText::new(&v.message).color(BAD).size(12.5));
            }
            // 3: run
            let ui = &mut cols[2];
            ui.label(RichText::new("Run").strong());
            egui::Grid::new("r3").num_columns(2).spacing([12.0, 3.0]).show(ui, |ui| {
                let t = &m.seconds;
                kv_short(ui, "Time", format!("{:.1} s (pack {:.1}, refine {:.1}, verify {:.1})", t.total, t.pack, t.refine, t.verify), format!("{:.1} s", t.total));
                kv_short(ui, "CPU time", format!("{:.1} s on {} threads", m.cpu_time_s, m.threads), format!("{:.1} s", m.cpu_time_s));
                kv(ui, "Peak memory", format!("{:.2} GB", m.peak_memory_bytes as f64 / (1u64 << 30) as f64));
                let energy = match &m.energy {
                    Some(e) => match e.total_j {
                        Some(j) => (format!("{j:.0} J measured"), format!("{j:.0} J")),
                        None => ("not measurable (CPU time is the proxy)".to_string(), "no sensor".to_string()),
                    },
                    None => ("not measured".to_string(), "none".to_string()),
                };
                kv_short(ui, "Energy", energy.0, energy.1);
                let why = match out.stop_reason {
                    pn_engine::StopReason::SinglePass => "single pass",
                    pn_engine::StopReason::Converged => "stopped early: converged",
                    pn_engine::StopReason::HeightFloor => "stopped early: lowest possible height",
                    pn_engine::StopReason::RoundLimit => "round limit reached",
                    pn_engine::StopReason::TimeBudget => "time budget reached",
                    pn_engine::StopReason::Cancelled => "cancelled",
                };
                let rounds = format!("{} round{}", m.search_rounds, if m.search_rounds == 1 { "" } else { "s" });
                let cells = m.packing_grid.as_ref().map(|g| format!(", {:.2} mm cells", out.grid.vox_to_mm(g.cell_voxels))).unwrap_or_default();
                kv_short(ui, "Search", format!("{rounds}, {why}{cells}"), rounds);
            });
            // 4: selection, unplaced parts, parameters
            let ui = &mut cols[3];
            if let Some(pl) = selected.and_then(|id| out.layout.placements.get(id as usize)) {
                let part = &self.job.parts.get(pl.part as usize);
                ui.label(RichText::new("Selected part").strong());
                if let Some(part) = part {
                    let ext = pn_engine::shapes::rotated_extent(&part.mesh, pl.rotation);
                    let v = out.grid.voxel_mm();
                    let r = pn_model::rotation_matrix(pl.rotation);
                    let axis = |row: usize| -> String {
                        let names = ["X", "Y", "Z"];
                        let mut best = 0;
                        for c in 1..3 {
                            if r[row][c].abs() > r[row][best].abs() {
                                best = c;
                            }
                        }
                        if r[row][best].abs() > 0.999 {
                            format!("{}{}", if r[row][best] < 0.0 { "-" } else { "+" }, names[best])
                        } else {
                            "tilted".to_string()
                        }
                    };
                    egui::Grid::new("r4").num_columns(2).spacing([12.0, 3.0]).show(ui, |ui| {
                        kv(ui, "Name", part.name.clone());
                        kv(ui, "Copy", format!("{} of {}", pl.copy + 1, part.quantity));
                        let at = pl.translation.map(|t| t as f64 * v);
                        kv_short(ui, "Position", format!("{:.2}, {:.2}, {:.2} mm", at[0], at[1], at[2]), format!("{:.1}, {:.1}, {:.1}", at[0], at[1], at[2]));
                        kv_short(ui, "Orientation", format!("#{}: part X,Y,Z from {} {} {}", pl.rotation, axis(0), axis(1), axis(2)), format!("#{}", pl.rotation));
                        let size = ext.map(|e| e as f64 / 1e6);
                        kv_short(ui, "Dimensions", format!("{:.2} × {:.2} × {:.2} mm", size[0], size[1], size[2]), format!("{:.1}×{:.1}×{:.1}", size[0], size[1], size[2]));
                    });
                }
            } else {
                ui.label(RichText::new(format!("Unplaced parts ({})", out.layout.unplaced.len())).strong());
                if out.layout.unplaced.is_empty() {
                    ui.label(dim("None. Click a part in the view to see its details."));
                } else {
                    egui::ScrollArea::vertical().id_salt("unplaced").max_height(70.0).show(ui, |ui| {
                        for u in &out.layout.unplaced {
                            let name = self.job.parts.get(u.part as usize).map(|p| p.name.as_str()).unwrap_or("?");
                            ui.label(dim(format!("{} copy {}: {}", name, u.copy + 1, u.detail)));
                        }
                    });
                }
                let p = &out.params;
                ui.label(dim(format!(
                    "Parameters used: {} µm voxels, {} × {} × {} mm, gaps {}/{} voxels, margin {}, seed {}",
                    p.voxel_size_um, p.build_volume_mm[0], p.build_volume_mm[1], p.build_volume_mm[2], p.gap_linear_voxels, p.gap_diagonal_voxels, p.wall_margin_voxels, p.seed
                )));
            }
        });
    }

    // -------------------------------------------------------------- right strip

    fn view_strip(&mut self, ui: &mut egui::Ui) {
        let Some(view) = self.view.as_mut() else { return };
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            ui.label(dim("View"));
            for (name, preset) in [("Iso", ViewPreset::Iso), ("Top", ViewPreset::Top), ("Front", ViewPreset::Front), ("Right", ViewPreset::Right)] {
                if ui.add(egui::Button::new(name).wrap_mode(egui::TextWrapMode::Extend).min_size(egui::vec2(58.0, 26.0))).clicked() {
                    view.view_preset(preset);
                }
            }
            if ui.add(egui::Button::new("Reset").wrap_mode(egui::TextWrapMode::Extend).min_size(egui::vec2(58.0, 26.0))).on_hover_text("Frame the build volume").clicked() {
                view.reset_camera();
            }
            ui.add_space(10.0);
            ui.separator();
            ui.label(dim("Z cut"));
            let top = self.outcome.as_ref().map(|o| o.metrics.build_height_mm as f32).unwrap_or(self.params.build_volume_mm[2] as f32).max(0.1);
            let have = self.outcome.is_some();
            let mut changed = ui.add_enabled(have, egui::Checkbox::new(&mut self.clip_on, "On")).on_hover_text("Hide everything above the cut height to see inside the build").changed();
            let h = (ui.available_height() - 40.0).max(80.0);
            ui.spacing_mut().slider_width = h;
            changed |= ui.add_enabled(have && self.clip_on, egui::Slider::new(&mut self.clip_z, 0.0..=top).vertical().show_value(false)).changed();
            ui.label(dim(if self.clip_on { format!("{:.1} mm", self.clip_z) } else { "off".to_string() }));
            if changed {
                view.set_clip_z(self.clip_on.then_some(self.clip_z));
            }
        });
    }

    fn windows(&mut self, ctx: &egui::Context) {
        if self.random.open {
            let mut open = true;
            let mut go = false;
            egui::Window::new("Random parts").collapsible(false).resizable(false).open(&mut open).anchor(egui::Align2::CENTER_CENTER, [0.0, -40.0]).show(ctx, |ui| {
                ui.label(dim("Fills the build with example parts so you can try a nest before loading real ones."));
                ui.add_space(4.0);
                egui::Grid::new("rnd").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    ui.label("Preset");
                    let name = |p: Preset| match p {
                        Preset::ManySmall => "Many small parts",
                        Preset::Mixed => "Mixed job",
                        Preset::LargeWithFiller => "A few large parts with filler",
                        Preset::Adversarial => "Adversarial (rings, hooks, deep pockets)",
                    };
                    egui::ComboBox::from_id_salt("preset").selected_text(name(self.random.preset)).width(260.0).show_ui(ui, |ui| {
                        for p in Preset::ALL {
                            ui.selectable_value(&mut self.random.preset, *p, name(*p));
                        }
                    });
                    ui.end_row();
                    ui.label("Amount");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut self.random.use_fill, false, "Count");
                        ui.add_enabled(!self.random.use_fill, egui::DragValue::new(&mut self.random.count).range(1..=5000).speed(0.5).suffix(" parts"));
                        ui.radio_value(&mut self.random.use_fill, true, "Fill");
                        ui.add_enabled(self.random.use_fill, egui::DragValue::new(&mut self.random.fill_percent).range(0.1..=60.0).speed(0.1).suffix(" % of volume").max_decimals(1));
                    });
                    ui.end_row();
                    ui.label("Part size");
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("sizemode").selected_text(["Preset default", "Absolute", "Relative to build"][self.random.size_mode]).show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.random.size_mode, 0, "Preset default");
                            ui.selectable_value(&mut self.random.size_mode, 1, "Absolute");
                            ui.selectable_value(&mut self.random.size_mode, 2, "Relative to build");
                        });
                        if self.random.size_mode > 0 {
                            let suffix = if self.random.size_mode == 1 { " mm" } else { " %" };
                            ui.add(egui::DragValue::new(&mut self.random.size_min).range(0.1..=1000.0).speed(0.2).suffix(suffix).max_decimals(1));
                            ui.label("to");
                            ui.add(egui::DragValue::new(&mut self.random.size_max).range(0.1..=1000.0).speed(0.2).suffix(suffix).max_decimals(1));
                        }
                    });
                    ui.end_row();
                    ui.label("Seed");
                    ui.label(dim(format!("{} (set under Settings, Advanced)", self.params.seed)));
                    ui.end_row();
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, "Generate", true, true, 140.0).clicked() {
                        go = true;
                    }
                });
            });
            if go {
                self.random.open = false;
                self.start_generate();
            } else if !open {
                self.random.open = false;
            }
        }
        if self.selftest_open {
            if let Some(rep) = self.selftest.clone() {
                let mut open = true;
                egui::Window::new("Self-test").collapsible(false).resizable(false).min_width(620.0).open(&mut open).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                    if rep.pass {
                        status(ui, Icon::Check, OK, RichText::new(format!("PASSED in {:.1} s", rep.seconds)).color(OK).strong().size(16.0));
                    } else {
                        status(ui, Icon::Cross, BAD, RichText::new(format!("FAILED in {:.1} s", rep.seconds)).color(BAD).strong().size(16.0));
                    }
                    ui.add_space(4.0);
                    egui::Grid::new("st").num_columns(4).spacing([12.0, 4.0]).show(ui, |ui| {
                        for c in &rep.checks {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                icon(ui, if c.pass { Icon::Check } else { Icon::Cross }, if c.pass { OK } else { BAD });
                                ui.label(RichText::new(if c.pass { "pass" } else { "fail" }).color(if c.pass { OK } else { BAD }));
                            });
                            ui.label(&c.name);
                            ui.label(dim(format!("{:.2} s", c.seconds)));
                            ui.add(egui::Label::new(dim(c.detail.clone())).wrap());
                            ui.end_row();
                        }
                    });
                });
                self.selftest_open = open;
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drain();
        if self.auto_nest && self.job.parts.is_empty() && self.busy_other.is_none() {
            self.random.count = 70;
            self.start_generate();
        }
        if let Some(mut w) = self.walk.take() {
            w.step(self, &ctx);
            self.walk = Some(w);
        }

        egui::Panel::left("side").resizable(false).exact_size(384.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("side_scroll").auto_shrink([false, false]).show(ui, |ui| {
                self.side_panel(ui);
            });
        });
        egui::Panel::bottom("results").resizable(false).exact_size(206.0).show(ui, |ui| {
            ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                self.results_panel(ui);
            });
        });
        egui::Panel::right("strip").resizable(false).exact_size(78.0).show(ui, |ui| {
            self.view_strip(ui);
        });
        if !self.notices.is_empty() {
            egui::Panel::top("notices").resizable(false).show(ui, |ui| {
                let mut dismiss: Option<usize> = None;
                for (i, (level, text)) in self.notices.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let (which, color) = match level {
                            Level::Info => (Icon::Info, TEXT_DIM),
                            Level::Warn => (Icon::Warn, WARN),
                            Level::Error => (Icon::Cross, BAD),
                        };
                        icon(ui, which, color);
                        ui.add(egui::Label::new(RichText::new(text).color(if *level == Level::Info { TEXT_DIM } else { TEXT })).wrap());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(egui::Button::new("Dismiss").frame(false)).clicked() {
                                dismiss = Some(i);
                            }
                        });
                    });
                }
                if let Some(i) = dismiss {
                    self.notices.remove(i);
                }
            });
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let rect = ui.max_rect();
            match self.view.as_mut() {
                Some(view) => {
                    // keep the outline in step with the build volume while there is no layout
                    // Only when it changes: a setter called every frame would
                    // keep the window repainting while idle.
                    if self.outcome.is_none() {
                        let b = self.params.build_volume_mm;
                        let bv = [b[0] as f32, b[1] as f32, b[2] as f32];
                        if b.iter().all(|e| e.is_finite() && *e > 0.0) && bv != self.shown_volume {
                            self.shown_volume = bv;
                            view.clear_scene_keep_volume(bv);
                        }
                    }
                    let r = view.ui(ui);
                    if let Some(hit) = r.clicked {
                        view.set_selected(hit);
                    }
                }
                None => {
                    ui.painter().rect_filled(rect, 0.0, BG);
                    ui.label("The 3D view needs a graphics adapter with Direct3D 12 or Vulkan support.");
                }
            }
            // hints over the view
            let painter = ui.painter();
            if self.outcome.is_none() && !self.busy_nest {
                let text = if self.job.parts.is_empty() { "Add parts or generate random parts to begin" } else { "Press Nest to arrange the parts in the build volume" };
                painter.text(rect.center_bottom() + egui::vec2(0.0, -28.0), egui::Align2::CENTER_BOTTOM, text, egui::FontId::proportional(15.0), TEXT_DIM);
            } else if self.outcome.is_some() {
                let mut hint = "Left drag: orbit · Right drag: pan · Wheel: zoom · Click: select".to_string();
                if self.simplified {
                    hint.push_str(" · display meshes simplified for speed");
                }
                painter.text(rect.left_bottom() + egui::vec2(12.0, -10.0), egui::Align2::LEFT_BOTTOM, hint, egui::FontId::proportional(12.0), TEXT_DIM);
            }
        });
        self.windows(&ctx);
        self.save_settings_if_changed();
    }
}
