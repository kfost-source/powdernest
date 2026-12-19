//! Turntable camera: orbit around a pivot with world Z kept up, perspective projection.

use crate::math::{self as m, M4, V3};
use crate::ViewPreset;

/// Vertical field of view (35°).
pub const FOV_Y: f32 = 35.0 * std::f32::consts::PI / 180.0;
const HALF_PI: f32 = std::f32::consts::FRAC_PI_2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Point the camera orbits around and looks at.
    pub pivot: V3,
    /// Azimuth of the eye around +Z, radians (0 = eye on +X side, -90° = eye on -Y side).
    pub yaw: f32,
    /// Elevation of the eye, radians, in [-90°, 90°] (90° = looking straight down).
    pub pitch: f32,
    /// Distance from the pivot to the eye, mm.
    pub dist: f32,
    /// Centre of the sphere that bounds everything drawn (for near/far and zoom limits).
    pub scene_center: V3,
    /// Radius of that sphere, mm (> 0).
    pub scene_radius: f32,
}

/// Replace non-finite or non-positive build-volume extents by 1 mm so the maths stays defined.
pub fn sanitize_volume(v: [f32; 3]) -> [f32; 3] {
    let f = |x: f32| if x.is_finite() && x > 1e-3 { x.min(1.0e6) } else { 1.0 };
    [f(v[0]), f(v[1]), f(v[2])]
}

pub fn preset_angles(preset: ViewPreset) -> (f32, f32) {
    let d = std::f32::consts::PI / 180.0;
    match preset {
        // Eye in front of and to the right of the volume, looking down: X runs to the right,
        // Y runs into the picture, Z is up; the origin is the left-most bottom corner.
        ViewPreset::Iso => (-60.0 * d, 28.0 * d),
        ViewPreset::Top => (-90.0 * d, HALF_PI),
        ViewPreset::Front => (-90.0 * d, 0.0),
        ViewPreset::Right => (0.0, 0.0),
    }
}

impl Camera {
    /// A camera framing `volume` (minimum corner at the origin) from `preset`.
    pub fn framing(volume: [f32; 3], preset: ViewPreset, aspect: f32) -> Camera {
        let (yaw, pitch) = preset_angles(preset);
        let mut c = Camera {
            pivot: [0.0; 3],
            yaw,
            pitch,
            dist: 1.0,
            scene_center: [0.0; 3],
            scene_radius: 1.0,
        };
        c.fit(volume, aspect);
        c
    }

    /// Keep the orientation, but centre on the volume and choose the distance so it fills the view.
    pub fn fit(&mut self, volume: [f32; 3], aspect: f32) {
        let v = sanitize_volume(volume);
        let half = m::scale(v, 0.5);
        self.pivot = half;
        self.scene_center = half;
        self.scene_radius = m::len(half).max(1e-3);
        let aspect = if aspect.is_finite() && aspect > 1e-3 { aspect } else { 1.0 };
        let (right, up, back) = self.basis();
        let ty = (FOV_Y * 0.5).tan();
        let tx = ty * aspect;
        let mut d = 0.0f32;
        for i in 0..8 {
            let c = [
                if i & 1 == 0 { -half[0] } else { half[0] },
                if i & 2 == 0 { -half[1] } else { half[1] },
                if i & 4 == 0 { -half[2] } else { half[2] },
            ];
            let (x, y, z) = (m::dot(c, right), m::dot(c, up), m::dot(c, back));
            d = d.max(z + y.abs() / ty).max(z + x.abs() / tx);
        }
        // Margin for the axis labels and so the outline never touches the widget border.
        self.dist = (d * 1.16).max(self.scene_radius * 0.05);
    }

    /// Set the bounding sphere of everything that is drawn (used for near/far planes).
    pub fn set_scene_bounds(&mut self, center: V3, radius: f32) {
        if m::finite3(center) && radius.is_finite() && radius > 0.0 {
            self.scene_center = center;
            self.scene_radius = radius;
        }
    }

    /// Camera frame in world space: (right, up, back). The camera looks along `-back`.
    pub fn basis(&self) -> (V3, V3, V3) {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let back = [cp * cy, cp * sy, sp];
        let right = [-sy, cy, 0.0];
        let up = m::cross(back, right);
        (right, up, back)
    }

    pub fn eye(&self) -> V3 {
        let (_, _, back) = self.basis();
        m::add(self.pivot, m::scale(back, self.dist))
    }

    /// World → view (camera looks along -Z of view space, +Y up).
    pub fn view(&self) -> M4 {
        let (r, u, b) = self.basis();
        let e = self.eye();
        [
            [r[0], u[0], b[0], 0.0],
            [r[1], u[1], b[1], 0.0],
            [r[2], u[2], b[2], 0.0],
            [-m::dot(r, e), -m::dot(u, e), -m::dot(b, e), 1.0],
        ]
    }

    /// Near and far plane distances derived from the scene bounding sphere.
    pub fn near_far(&self) -> (f32, f32) {
        let (_, _, back) = self.basis();
        let r = self.scene_radius.max(1e-4);
        // Distance of the sphere centre in front of the eye.
        let dc = m::dot(m::sub(self.eye(), self.scene_center), back);
        let far = (dc + r * 1.05).max(r * 0.02);
        let near = (dc - r * 1.05).max(far * 2.0e-4);
        (near, far.max(near * 1.01))
    }

    /// Perspective projection, right-handed, depth in [0, 1] (wgpu convention).
    pub fn proj(&self, aspect: f32) -> M4 {
        let aspect = if aspect.is_finite() && aspect > 1e-6 { aspect } else { 1.0 };
        let (near, far) = self.near_far();
        let f = 1.0 / (FOV_Y * 0.5).tan();
        [
            [f / aspect, 0.0, 0.0, 0.0],
            [0.0, f, 0.0, 0.0],
            [0.0, 0.0, far / (near - far), -1.0],
            [0.0, 0.0, near * far / (near - far), 0.0],
        ]
    }

    pub fn view_proj(&self, aspect: f32) -> M4 {
        m::mul(&self.proj(aspect), &self.view())
    }

    /// World point → (x, y, depth): x, y in the same units as `size` with the origin at the
    /// top-left and y down; depth in [0, 1]. `None` if the point is behind the eye.
    pub fn project(&self, p: V3, size: [f32; 2]) -> Option<[f32; 3]> {
        let aspect = size[0] / size[1];
        let c = m::xform4(&self.view_proj(aspect), [p[0], p[1], p[2], 1.0]);
        if !(c[3] > 1e-6) {
            return None;
        }
        let ndc = [c[0] / c[3], c[1] / c[3], c[2] / c[3]];
        Some([(ndc[0] * 0.5 + 0.5) * size[0], (0.5 - ndc[1] * 0.5) * size[1], ndc[2]])
    }

    /// Inverse of [`Self::project`].
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn unproject(&self, px: [f32; 2], depth: f32, size: [f32; 2]) -> Option<V3> {
        if !(size[0] > 0.0 && size[1] > 0.0) {
            return None;
        }
        let aspect = size[0] / size[1];
        let inv = m::inverse(&self.view_proj(aspect))?;
        let ndc = [px[0] / size[0] * 2.0 - 1.0, 1.0 - px[1] / size[1] * 2.0, depth, 1.0];
        let w = m::xform4(&inv, ndc);
        if w[3].abs() < 1e-12 {
            return None;
        }
        let p = [w[0] / w[3], w[1] / w[3], w[2] / w[3]];
        m::finite3(p).then_some(p)
    }

    /// Ray through a widget position: (origin = eye, unit direction).
    pub fn ray(&self, px: [f32; 2], size: [f32; 2]) -> (V3, V3) {
        let (right, up, back) = self.basis();
        let ty = (FOV_Y * 0.5).tan();
        let (w, h) = (size[0].max(1e-3), size[1].max(1e-3));
        let x = (px[0] / w * 2.0 - 1.0) * ty * (w / h);
        let y = (1.0 - px[1] / h * 2.0) * ty;
        let d = m::add(m::add(m::scale(right, x), m::scale(up, y)), m::scale(back, -1.0));
        (self.eye(), m::norm(d))
    }

    /// World units per screen unit at the pivot depth, for a view `height` units tall.
    pub fn units_per_px(&self, height: f32) -> f32 {
        2.0 * self.dist * (FOV_Y * 0.5).tan() / height.max(1e-3)
    }

    /// Turntable orbit by a pointer movement in screen units.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        const SPEED: f32 = 0.0065; // rad per point: ~480 pt for a half turn
        self.yaw = wrap_angle(self.yaw - dx * SPEED);
        self.pitch = (self.pitch + dy * SPEED).clamp(-HALF_PI, HALF_PI);
    }

    /// Pan so the scene follows the pointer.
    pub fn pan(&mut self, dx: f32, dy: f32, height: f32) {
        let (right, up, _) = self.basis();
        let k = self.units_per_px(height);
        let shift = m::add(m::scale(right, -dx * k), m::scale(up, dy * k));
        self.pivot = self.clamp_pivot(m::add(self.pivot, shift));
    }

    /// Multiply the distance by `factor` (< 1 zooms in) keeping the point under `cursor` fixed.
    pub fn zoom(&mut self, factor: f32, cursor: Option<[f32; 2]>, size: [f32; 2]) {
        if !(factor.is_finite() && factor > 0.0) {
            return;
        }
        let r = self.scene_radius.max(1e-4);
        let new_dist = (self.dist * factor).clamp(r * 0.02, r * 40.0);
        let s = new_dist / self.dist;
        if let Some(c) = cursor {
            // Point under the cursor on the plane through the pivot facing the camera.
            let (right, up, _) = self.basis();
            let k = self.units_per_px(size[1]);
            let ox = (c[0] - size[0] * 0.5) * k;
            let oy = (size[1] * 0.5 - c[1]) * k;
            let target = m::add(self.pivot, m::add(m::scale(right, ox), m::scale(up, oy)));
            // Scaling the view about `target` by s moves the pivot towards it.
            let p = m::add(target, m::scale(m::sub(self.pivot, target), s));
            self.pivot = self.clamp_pivot(p);
        }
        self.dist = new_dist;
    }

    /// Orbit around a new point without changing orientation or distance.
    pub fn set_pivot(&mut self, p: V3) {
        if m::finite3(p) {
            self.pivot = self.clamp_pivot(p);
        }
    }

    pub fn set_angles(&mut self, yaw: f32, pitch: f32) {
        self.yaw = wrap_angle(yaw);
        self.pitch = pitch.clamp(-HALF_PI, HALF_PI);
    }

    /// The pivot may not wander further than a few scene radii, so the scene cannot be lost.
    fn clamp_pivot(&self, p: V3) -> V3 {
        let d = m::sub(p, self.scene_center);
        let l = m::len(d);
        let max = self.scene_radius * 4.0;
        if !m::finite3(p) {
            self.pivot
        } else if l > max {
            m::add(self.scene_center, m::scale(d, max / l))
        } else {
            p
        }
    }
}

fn wrap_angle(a: f32) -> f32 {
    if !a.is_finite() {
        return 0.0;
    }
    let two_pi = std::f32::consts::TAU;
    let mut a = a % two_pi;
    if a > std::f32::consts::PI {
        a -= two_pi;
    } else if a < -std::f32::consts::PI {
        a += two_pi;
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [1280.0, 800.0];
    const PRESETS: [ViewPreset; 4] = [ViewPreset::Iso, ViewPreset::Top, ViewPreset::Front, ViewPreset::Right];

    #[test]
    fn project_unproject_round_trip() {
        for vol in [[100.0, 100.0, 100.0], [300.0, 250.0, 320.0], [10.0, 10.0, 10.0]] {
            for preset in PRESETS {
                let cam = Camera::framing(vol, preset, SIZE[0] / SIZE[1]);
                for p in [[0.0, 0.0, 0.0], [vol[0], vol[1], vol[2]], [vol[0] * 0.3, vol[1] * 0.8, vol[2] * 0.1]] {
                    let s = cam.project(p, SIZE).expect("in front of the camera");
                    assert!((0.0..=1.0).contains(&s[2]), "depth {} out of range", s[2]);
                    let q = cam.unproject([s[0], s[1]], s[2], SIZE).expect("unproject");
                    let tol = m::len(vol) * 2e-3;
                    assert!(m::len(m::sub(p, q)) < tol, "{preset:?} {vol:?}: {p:?} -> {s:?} -> {q:?}");
                }
            }
        }
    }

    #[test]
    fn presets_look_at_volume_centre() {
        let vol = [120.0, 80.0, 200.0];
        let centre = [60.0, 40.0, 100.0];
        for preset in PRESETS {
            let cam = Camera::framing(vol, preset, SIZE[0] / SIZE[1]);
            let s = cam.project(centre, SIZE).expect("centre visible");
            assert!((s[0] - SIZE[0] * 0.5).abs() < 0.5 && (s[1] - SIZE[1] * 0.5).abs() < 0.5, "{preset:?}: {s:?}");
            // The whole volume is inside the view.
            for i in 0..8 {
                let c = [
                    if i & 1 == 0 { 0.0 } else { vol[0] },
                    if i & 2 == 0 { 0.0 } else { vol[1] },
                    if i & 4 == 0 { 0.0 } else { vol[2] },
                ];
                let p = cam.project(c, SIZE).expect("corner visible");
                assert!(p[0] > 0.0 && p[0] < SIZE[0] && p[1] > 0.0 && p[1] < SIZE[1], "{preset:?}: corner {c:?} at {p:?}");
                assert!(p[2] > 0.0 && p[2] < 1.0);
            }
        }
    }

    #[test]
    fn axes_are_right_handed_with_z_up() {
        let vol = [100.0, 100.0, 100.0];
        let o = [0.0, 0.0, 0.0];
        let at = |cam: &Camera, p: V3| cam.project(p, SIZE).unwrap();
        // Iso: Z points up on screen, X to the right.
        let cam = Camera::framing(vol, ViewPreset::Iso, 1.6);
        assert!(at(&cam, [0.0, 0.0, 50.0])[1] < at(&cam, o)[1]);
        assert!(at(&cam, [50.0, 0.0, 0.0])[0] > at(&cam, o)[0]);
        // Top: X right, Y up on screen.
        let cam = Camera::framing(vol, ViewPreset::Top, 1.6);
        assert!(at(&cam, [50.0, 0.0, 0.0])[0] > at(&cam, o)[0]);
        assert!(at(&cam, [0.0, 50.0, 0.0])[1] < at(&cam, o)[1]);
        // Front: X right, Z up.
        let cam = Camera::framing(vol, ViewPreset::Front, 1.6);
        assert!(at(&cam, [50.0, 0.0, 0.0])[0] > at(&cam, o)[0]);
        assert!(at(&cam, [0.0, 0.0, 50.0])[1] < at(&cam, o)[1]);
        // Right: Y right, Z up.
        let cam = Camera::framing(vol, ViewPreset::Right, 1.6);
        assert!(at(&cam, [0.0, 50.0, 0.0])[0] > at(&cam, o)[0]);
        assert!(at(&cam, [0.0, 0.0, 50.0])[1] < at(&cam, o)[1]);
        // The basis is right-handed for every preset: right × up = back.
        for preset in PRESETS {
            let (r, u, b) = Camera::framing(vol, preset, 1.6).basis();
            let c = m::cross(r, u);
            assert!(m::len(m::sub(c, b)) < 1e-5, "{preset:?}");
        }
    }

    #[test]
    fn ray_matches_unproject() {
        let cam = Camera::framing([100.0, 60.0, 80.0], ViewPreset::Iso, SIZE[0] / SIZE[1]);
        let px = [300.0, 620.0];
        let (o, d) = cam.ray(px, SIZE);
        let far = cam.unproject(px, 0.9, SIZE).unwrap();
        let v = m::norm(m::sub(far, o));
        assert!(m::len(m::sub(v, d)) < 1e-3, "{v:?} vs {d:?}");
    }

    #[test]
    fn zoom_keeps_cursor_point_and_survives_odd_input() {
        let mut cam = Camera::framing([100.0, 100.0, 100.0], ViewPreset::Iso, 1.6);
        let cursor = [900.0, 200.0];
        let before = cam.unproject(cursor, 0.5, SIZE).unwrap();
        let _ = before;
        // The point on the pivot plane under the cursor stays put.
        let k = cam.units_per_px(SIZE[1]);
        let (r, u, _) = cam.basis();
        let target = m::add(cam.pivot, m::add(m::scale(r, (cursor[0] - 640.0) * k), m::scale(u, (400.0 - cursor[1]) * k)));
        let a = cam.project(target, SIZE).unwrap();
        cam.zoom(0.5, Some(cursor), SIZE);
        let b = cam.project(target, SIZE).unwrap();
        assert!((a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5, "{a:?} {b:?}");
        cam.zoom(f32::NAN, None, SIZE);
        cam.zoom(0.0, None, SIZE);
        cam.orbit(f32::NAN, 1.0e9);
        cam.pan(1.0e30, 0.0, 0.0);
        assert!(cam.dist.is_finite() && m::finite3(cam.pivot) && cam.yaw.is_finite() && cam.pitch.is_finite());
        let (near, far) = cam.near_far();
        assert!(near > 0.0 && far > near);
    }

    #[test]
    fn small_and_large_builds_have_sane_depth_ranges() {
        for s in [10.0f32, 300.0, 2000.0] {
            let cam = Camera::framing([s, s, s], ViewPreset::Iso, 1.6);
            let (near, far) = cam.near_far();
            assert!(near > 0.0 && far / near < 50.0, "size {s}: near {near} far {far}");
        }
    }
}
