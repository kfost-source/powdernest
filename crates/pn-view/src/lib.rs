//! Interactive 3D preview for PowderNest: an egui widget that renders placed part meshes
//! inside a build-volume outline with wgpu.
//!
//! # Coordinates
//!
//! Right-handed, Z up (the build direction), millimetres, origin at the minimum corner of
//! the build volume. Item transforms are column-major model → world matrices.
//!
//! # Required `eframe::NativeOptions`
//!
//! The viewport draws through an [`egui_wgpu`](eframe::egui_wgpu) paint callback, i.e. directly
//! into the render pass egui itself draws into. eframe creates that pass from the application's
//! [`eframe::NativeOptions`], and render pipelines must match its attachments exactly, so the
//! application has to start eframe with:
//!
//! * `renderer: eframe::Renderer::Wgpu`
//! * `multisampling: 4` — egui renders into a 4× MSAA colour target that is resolved to the surface;
//! * `depth_buffer: 32` — egui attaches a `Depth32Float` buffer, cleared to 1.0 every frame
//!   (egui's own pipelines ignore it: compare `Always`, no writes);
//! * `stencil_buffer: 0`.
//!
//! [`recommended_native_options`] returns exactly that (plus the window size); use it and set
//! the title / icon on top. With other values wgpu reports a validation error on the first
//! frame (which eframe turns into a panic). An application that needs different values can
//! create the widget with [`Viewport::with_pass`].
//!
//! The colour target egui picks is a "gamma" format (`Rgba8Unorm` / `Bgra8Unorm`); the shaders
//! compute in linear light and encode to sRGB themselves, so [`SceneItem::color`] and
//! [`part_color`] are linear RGB.
//!
//! # Repainting
//!
//! The widget has no animation and never asks for continuous repaints. egui repaints when
//! input arrives; the setters ([`Viewport::set_scene`], [`Viewport::set_selected`], …) request
//! a single repaint when they change something. Per frame the GPU work is the draw calls plus,
//! if the camera moved, one 176-byte uniform write. Instance data is uploaded only when the
//! scene, selection or hover changes; meshes only in [`Viewport::set_scene`] (and only meshes
//! whose `Arc` was not in the previous scene).
//!
//! # Example
//!
//! ```no_run
//! struct App { view: pn_view::Viewport }
//!
//! impl eframe::App for App {
//!     fn ui(&mut self, ui: &mut eframe::egui::Ui, _frame: &mut eframe::Frame) {
//!         eframe::egui::CentralPanel::no_frame().show(ui, |ui| {
//!             let r = self.view.ui(ui);
//!             if let Some(hit) = r.clicked {
//!                 self.view.set_selected(hit);
//!             }
//!         });
//!     }
//! }
//!
//! fn main() -> eframe::Result {
//!     let mut options = pn_view::recommended_native_options();
//!     options.viewport = options.viewport.with_title("PowderNest");
//!     eframe::run_native("PowderNest", options, Box::new(|cc| {
//!         let mut view = pn_view::Viewport::new(cc).ok_or("the wgpu renderer is required")?;
//!         view.set_scene(pn_view::shapes::demo_scene());
//!         Ok(Box::new(App { view }))
//!     }))
//! }
//! ```

// `!(a > b)` is used on purpose throughout: unlike `a <= b` it is also true for NaN, which is
// how odd input (NaN sizes, degenerate triangles) is rejected without panicking.
#![allow(clippy::neg_cmp_op_on_partial_ord)]
#![allow(clippy::chunks_exact_to_as_chunks)]

mod cam;
mod color;
mod gpu;
mod math;
mod off;
mod pick;
pub mod shapes;
mod simp;
mod view;

use eframe::egui;

pub use color::{part_color, ACCENT_SRGB, BACKGROUND_SRGB};
pub use off::render_offscreen;
pub use simp::simplify;
pub use view::{Viewport, DEPTH_BITS, MSAA_SAMPLES};

/// A triangle mesh for display, positions in millimetres in the mesh's own frame.
///
/// Triangles are `indices` taken three at a time, counter-clockwise seen from outside.
/// Triangles with an index out of range are ignored, as is an incomplete trailing triangle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayMesh {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

/// One placed instance.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneItem {
    /// Index into [`Scene::meshes`]. Items with an index out of range are not drawn.
    pub mesh: usize,
    /// Column-major model → world matrix, millimetres.
    pub transform: [[f32; 4]; 4],
    /// Linear RGB.
    pub color: [f32; 3],
    /// Reported by picking and used for selection.
    pub id: u32,
}

/// Everything the viewport shows.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    /// Unique meshes; many items may refer to the same one (they are drawn instanced).
    pub meshes: Vec<std::sync::Arc<DisplayMesh>>,
    pub items: Vec<SceneItem>,
    /// Size of the build volume in millimetres; its minimum corner is the origin.
    pub build_volume_mm: [f32; 3],
}

/// What happened in the viewport during one [`Viewport::ui`] call.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewportResponse {
    /// `Some(Some(id))` = a part was clicked, `Some(None)` = empty space clicked,
    /// `None` = no click this frame. A drag is never a click.
    pub clicked: Option<Option<u32>>,
    /// The part under the pointer, if any.
    pub hovered: Option<u32>,
    /// The picture changed because of user input this frame (camera moved or hover changed).
    pub changed: bool,
}

/// Standard view directions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ViewPreset {
    /// Three-quarter view from the front right, looking down; Z up.
    Iso,
    /// Straight down: X to the right, Y up on screen.
    Top,
    /// From the front (-Y): X to the right, Z up.
    Front,
    /// From the right (+X): Y to the right, Z up.
    Right,
}

/// The [`eframe::NativeOptions`] the viewport needs: wgpu renderer, 4× multisampling and a
/// 32-bit depth buffer, with a 1600×900 initial window and a 1280×720 minimum size.
/// The title is left to the caller.
pub fn recommended_native_options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1600.0, 900.0]).with_min_inner_size([1280.0, 720.0]),
        renderer: eframe::Renderer::Wgpu,
        multisampling: MSAA_SAMPLES,
        depth_buffer: DEPTH_BITS,
        stencil_buffer: 0,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_options_request_depth_and_msaa() {
        let o = recommended_native_options();
        assert_eq!(o.multisampling, 4);
        assert_eq!(o.depth_buffer, 32);
        assert_eq!(o.stencil_buffer, 0);
        assert_eq!(
            eframe::egui_wgpu::depth_format_from_bits(o.depth_buffer, o.stencil_buffer),
            Some(eframe::wgpu::TextureFormat::Depth32Float)
        );
        assert_eq!(o.viewport.inner_size, Some(egui::vec2(1600.0, 900.0)));
        assert_eq!(o.viewport.min_inner_size, Some(egui::vec2(1280.0, 720.0)));
    }
}
