//! The interactive viewport widget.

use std::sync::Arc;

use eframe::egui;
use eframe::egui_wgpu;
use eframe::wgpu;

use crate::cam::{preset_angles, Camera};
use crate::color::{AXIS_SRGB, BACKGROUND_SRGB};
use crate::gpu::{self, DrawList, Gfx, Globals, Hit, PassCfg, Pipelines, LABEL_REACH};
use crate::math as m;
use crate::{Scene, ViewPreset, ViewportResponse};

/// Multisampling the viewport expects from the egui render pass (`NativeOptions::multisampling`).
pub const MSAA_SAMPLES: u16 = 4;
/// Depth bits the viewport expects (`NativeOptions::depth_buffer`), i.e. `Depth32Float`.
pub const DEPTH_BITS: u8 = 32;

/// The paint callback: owns nothing but shared handles, issues the draw calls into egui's pass.
struct PaintCb {
    pipes: Arc<Pipelines>,
    list: Arc<DrawList>,
    clip_on: bool,
}

impl egui_wgpu::CallbackTrait for PaintCb {
    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        _callback_resources: &egui_wgpu::CallbackResources,
    ) {
        // egui has already set the viewport to the widget rectangle and the scissor to its clip rectangle.
        gpu::draw(&self.pipes, &self.list, self.clip_on, render_pass);
    }
}

/// What the last hover pick was computed for; identical input is never picked twice.
#[derive(Clone, Copy, PartialEq)]
struct HoverKey {
    pos: [f32; 2],
    size: [f32; 2],
    cam: Camera,
    clip_z: Option<f32>,
    scene: u64,
}

/// Interactive 3D preview of a [`Scene`]. See the crate documentation for the required
/// [`eframe::NativeOptions`].
pub struct Viewport {
    gfx: Gfx,
    ctx: egui::Context,
    cam: Camera,
    /// Re-frame the volume at the next `ui` call, when the real aspect ratio is known.
    fit_pending: bool,
    aspect: f32,
    selected: Option<u32>,
    hovered: Option<u32>,
    clip_z: Option<f32>,
    hover_key: Option<HoverKey>,
    scene_generation: u64,
}

impl Viewport {
    /// Create the viewport. Returns `None` if there is no wgpu render state (eframe is not
    /// running on the wgpu renderer).
    ///
    /// The application **must** run with the options of [`crate::recommended_native_options`]
    /// (4× multisampling and a 32-bit depth buffer); see the crate documentation.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Option<Viewport> {
        Self::with_pass(cc, MSAA_SAMPLES as u32, DEPTH_BITS)
    }

    /// Like [`Self::new`] for an application that deliberately runs with other
    /// `NativeOptions::multisampling` / `depth_buffer` values. Both must match the options
    /// passed to `eframe::run_native` exactly. Returns `None` without a wgpu render state or
    /// when `depth_buffer_bits` does not name a depth format (a depth buffer is required).
    pub fn with_pass(cc: &eframe::CreationContext<'_>, multisampling: u32, depth_buffer_bits: u8) -> Option<Viewport> {
        let rs = cc.wgpu_render_state.as_ref()?;
        let depth = egui_wgpu::depth_format_from_bits(depth_buffer_bits, 0)?;
        if !depth.has_depth_aspect() {
            return None;
        }
        let cfg = PassCfg { color: rs.target_format, depth, samples: multisampling.max(1) };
        let gfx = Gfx::new(rs.device.clone(), rs.queue.clone(), cfg, false);
        let aspect = 16.0 / 9.0;
        let cam = Camera::framing(gfx.volume(), ViewPreset::Iso, aspect);
        Some(Viewport {
            gfx,
            ctx: cc.egui_ctx.clone(),
            cam,
            fit_pending: true,
            aspect,
            selected: None,
            hovered: None,
            clip_z: None,
            hover_key: None,
            scene_generation: 0,
        })
    }

    /// Replaces the scene and uploads GPU buffers; keeps the camera unless the build volume changed.
    ///
    /// Meshes that are the same `Arc` as in the previous scene are not uploaded again.
    /// When the build volume changes the view is re-framed (orientation is kept).
    /// The selection is kept (it is an id); hover is cleared.
    pub fn set_scene(&mut self, scene: Scene) {
        let old = self.gfx.volume();
        self.gfx.set_scene(&scene);
        if self.gfx.volume() != old {
            self.fit_pending = true;
            self.cam.fit(self.gfx.volume(), self.aspect);
        }
        self.apply_bounds();
        self.hovered = None;
        self.hover_key = None;
        self.scene_generation += 1;
        self.ctx.request_repaint();
    }

    /// Remove all items, keeping (or changing) the build volume.
    pub fn clear_scene_keep_volume(&mut self, build_volume_mm: [f32; 3]) {
        self.set_scene(Scene { meshes: Vec::new(), items: Vec::new(), build_volume_mm });
    }

    /// Highlight the item with this id (the viewport never changes the selection by itself).
    pub fn set_selected(&mut self, id: Option<u32>) {
        if self.selected != id {
            self.selected = id;
            self.ctx.request_repaint();
        }
    }

    pub fn selected(&self) -> Option<u32> {
        self.selected
    }

    /// Hide everything above this height (world Z, mm); `None` = off. Non-finite values turn it off.
    pub fn set_clip_z(&mut self, z_mm: Option<f32>) {
        let z = z_mm.filter(|z| z.is_finite());
        if self.clip_z != z {
            self.clip_z = z;
            self.ctx.request_repaint();
        }
    }

    pub fn clip_z(&self) -> Option<f32> {
        self.clip_z
    }

    /// Frame the build volume, Z up, three-quarter view.
    pub fn reset_camera(&mut self) {
        self.view_preset(ViewPreset::Iso);
    }

    /// Look at the build volume from a standard direction and frame it.
    pub fn view_preset(&mut self, preset: ViewPreset) {
        let (yaw, pitch) = preset_angles(preset);
        self.cam.set_angles(yaw, pitch);
        self.cam.fit(self.gfx.volume(), self.aspect);
        self.apply_bounds();
        self.fit_pending = true;
        self.ctx.request_repaint();
    }

    /// Number of items of the current scene that are drawn (items with an invalid mesh index,
    /// an empty mesh or a non-finite transform are skipped).
    pub fn drawn_items(&self) -> usize {
        self.gfx.item_count()
    }

    /// Triangles submitted per frame (all instances).
    pub fn drawn_triangles(&self) -> u64 {
        self.gfx.triangle_count()
    }

    fn apply_bounds(&mut self) {
        let (c, r) = self.gfx.bounding_sphere();
        self.cam.set_scene_bounds(c, r);
    }

    fn pick(&self, pos: [f32; 2], size: [f32; 2]) -> Option<Hit> {
        let (o, d) = self.cam.ray(pos, size);
        self.gfx.pick(o, d, self.clip_z)
    }

    /// Allocates all available space, handles input and issues the paint callback.
    ///
    /// Input: left drag orbits (Z stays up), right or middle drag or Shift + left drag pans,
    /// the wheel zooms towards the cursor, a click reports what was hit, a double click on a
    /// part makes it the orbit pivot (on empty space: back to the centre of the build volume).
    ///
    /// The widget never requests repaints on its own while idle: it relies on egui repainting
    /// when input arrives, and every setter requests one repaint when it changes something.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> ViewportResponse {
        let mut out = ViewportResponse { clicked: None, hovered: self.hovered, changed: false };
        let avail = ui.available_size();
        let sane = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0e5) } else { 0.0 };
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(sane(avail.x), sane(avail.y)), egui::Sense::click_and_drag());
        let size = [rect.width(), rect.height()];
        if !(size[0] >= 2.0 && size[1] >= 2.0) {
            // Nothing to draw into (collapsed panel, minimised window).
            return out;
        }
        let before = (self.cam, self.hovered);

        self.aspect = size[0] / size[1];
        if self.fit_pending {
            self.fit_pending = false;
            self.cam.fit(self.gfx.volume(), self.aspect);
            self.apply_bounds();
        }

        let local = |p: egui::Pos2| [p.x - rect.min.x, p.y - rect.min.y];

        // egui may run the ui code twice for one frame (a discarded first pass); pointer deltas
        // and clicks are the same in both passes and must only be applied once.
        let first_pass = ui.ctx().current_pass_index() == 0;

        // --- Camera ---------------------------------------------------------------------
        if first_pass && resp.dragged() {
            let delta = resp.drag_delta();
            let (primary, secondary, middle, shift) = ui.input(|i| {
                (
                    i.pointer.button_down(egui::PointerButton::Primary),
                    i.pointer.button_down(egui::PointerButton::Secondary),
                    i.pointer.button_down(egui::PointerButton::Middle),
                    i.modifiers.shift,
                )
            });
            if delta != egui::Vec2::ZERO {
                if secondary || middle || (primary && shift) {
                    self.cam.pan(delta.x, delta.y, size[1]);
                } else if primary {
                    self.cam.orbit(delta.x, delta.y);
                }
            }
        }
        if let Some(p) = resp.hover_pos().filter(|_| first_pass) {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta()));
            let mut factor = 1.0f32;
            if scroll.y != 0.0 && scroll.y.is_finite() {
                factor *= (-scroll.y * 0.0025).exp();
                // The wheel is ours here: do not let an enclosing scroll area use it as well.
                ui.ctx().input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
            }
            if pinch.is_finite() && pinch > 0.0 && pinch != 1.0 {
                factor /= pinch;
            }
            if factor != 1.0 {
                self.cam.zoom(factor, Some(local(p)), size);
            }
        }

        // --- Click / double click ----------------------------------------------------------
        if first_pass && resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let hit = self.pick(local(p), size);
                out.clicked = Some(hit.map(|h| h.id));
                if resp.double_clicked() {
                    match hit {
                        Some(h) => self.cam.set_pivot(h.center),
                        None => self.cam.set_pivot(m::scale(self.gfx.volume(), 0.5)),
                    }
                }
            }
        }

        // --- Hover -------------------------------------------------------------------------
        let busy = resp.dragged() || resp.is_pointer_button_down_on();
        if !busy {
            match resp.hover_pos() {
                Some(p) => {
                    let key = HoverKey {
                        pos: local(p),
                        size,
                        cam: self.cam,
                        clip_z: self.clip_z,
                        scene: self.scene_generation,
                    };
                    if self.hover_key != Some(key) {
                        self.hover_key = Some(key);
                        self.hovered = self.pick(key.pos, size).map(|h| h.id);
                    }
                }
                None => {
                    self.hover_key = None;
                    self.hovered = None;
                }
            }
        }

        // --- Draw --------------------------------------------------------------------------
        // Both calls are no-ops unless something actually changed.
        self.gfx.refresh(self.selected, self.hovered);
        let ppp = ui.pixels_per_point();
        let globals = Globals::new(&self.cam, [size[0] * ppp, size[1] * ppp], ppp, self.clip_z, self.gfx.pipes.encode_srgb);
        self.gfx.write_globals(&globals);

        if ui.is_rect_visible(rect) {
            let painter = ui.painter_at(rect);
            let [r, g, b] = BACKGROUND_SRGB;
            painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(r, g, b));
            painter.add(egui_wgpu::Callback::new_paint_callback(
                rect,
                PaintCb { pipes: Arc::clone(&self.gfx.pipes), list: self.gfx.list(), clip_on: globals.clip_on() },
            ));

            // Axis letters just beyond the tips of the triad.
            let reach = gpu::axis_length(self.gfx.volume()) * LABEL_REACH;
            for (k, name) in ["X", "Y", "Z"].iter().enumerate() {
                let mut tip = [0.0f32; 3];
                tip[k] = reach;
                if let Some(s) = self.cam.project(tip, size) {
                    if (0.0..=1.0).contains(&s[2]) {
                        let [r, g, b] = AXIS_SRGB[k];
                        painter.text(
                            egui::pos2(rect.min.x + s[0], rect.min.y + s[1]),
                            egui::Align2::CENTER_CENTER,
                            name,
                            egui::FontId::proportional(12.0),
                            egui::Color32::from_rgb(r, g, b),
                        );
                    }
                }
            }
        }

        out.hovered = self.hovered;
        out.changed = before != (self.cam, self.hovered);
        out
    }
}
