//! Simple procedural meshes and a small demonstration scene (used by the tests and the demo).

use std::sync::Arc;

use crate::math as m;
use crate::{part_color, DisplayMesh, Scene, SceneItem};

/// An axis-aligned box with its minimum corner at the origin (8 vertices, 12 triangles, outward winding).
pub fn cuboid(size: [f32; 3]) -> DisplayMesh {
    let mut positions = Vec::with_capacity(8);
    for i in 0..8u32 {
        positions.push([
            if i & 1 == 0 { 0.0 } else { size[0] },
            if i & 2 == 0 { 0.0 } else { size[1] },
            if i & 4 == 0 { 0.0 } else { size[2] },
        ]);
    }
    #[rustfmt::skip]
    let indices = vec![
        0, 2, 3, 0, 3, 1, // bottom
        4, 5, 7, 4, 7, 6, // top
        0, 1, 5, 0, 5, 4, // front (-Y)
        2, 6, 7, 2, 7, 3, // back (+Y)
        0, 4, 6, 0, 6, 2, // left (-X)
        1, 3, 7, 1, 7, 5, // right (+X)
    ];
    DisplayMesh { positions, indices }
}

/// A sphere centred on the origin with `2 * segments * (rings - 1)` triangles, outward winding.
pub fn uv_sphere(radius: f32, segments: u32, rings: u32) -> DisplayMesh {
    let segs = segments.clamp(3, 4096);
    let rings = rings.clamp(2, 4096);
    let mut positions = Vec::with_capacity((2 + (rings - 1) * segs) as usize);
    positions.push([0.0, 0.0, radius]);
    for i in 1..rings {
        let theta = std::f32::consts::PI * i as f32 / rings as f32;
        let (st, ct) = theta.sin_cos();
        for j in 0..segs {
            let phi = std::f32::consts::TAU * j as f32 / segs as f32;
            let (sp, cp) = phi.sin_cos();
            positions.push([radius * st * cp, radius * st * sp, radius * ct]);
        }
    }
    positions.push([0.0, 0.0, -radius]);
    let bottom = positions.len() as u32 - 1;
    let at = |ring: u32, j: u32| 1 + (ring - 1) * segs + (j % segs);
    let mut indices = Vec::with_capacity((6 * segs * (rings - 1)) as usize);
    for j in 0..segs {
        indices.extend_from_slice(&[0, at(1, j), at(1, j + 1)]);
    }
    for i in 1..rings - 1 {
        for j in 0..segs {
            let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    for j in 0..segs {
        indices.extend_from_slice(&[bottom, at(rings - 1, j + 1), at(rings - 1, j)]);
    }
    DisplayMesh { positions, indices }
}

/// Model matrix: scale, then rotate about Z by `rot_z_deg`, then translate.
pub fn placement(translate: [f32; 3], rot_z_deg: f32, scale: [f32; 3]) -> [[f32; 4]; 4] {
    m::mul(&m::translation(translate), &m::mul(&m::rotation_z(rot_z_deg.to_radians()), &m::scaling(scale)))
}

/// A 100 mm cube build volume holding thirteen boxes and spheres (two unique meshes, instanced)
/// stacked in two layers. Item ids are 0..13 and colours are `part_color(id)`.
pub fn demo_scene() -> Scene {
    let cube = Arc::new(cuboid([1.0, 1.0, 1.0]));
    let sphere = Arc::new(uv_sphere(1.0, 96, 48));
    let mut items = Vec::new();
    let mut add = |mesh: usize, transform: [[f32; 4]; 4]| {
        let id = items.len() as u32;
        items.push(SceneItem { mesh, transform, color: part_color(id as usize), id });
    };
    let boxed = |min: [f32; 3], size: [f32; 3]| placement(min, 0.0, size);
    let ball = |c: [f32; 3], r: f32| placement(c, 0.0, [r, r, r]);
    // Lower layer, resting on the floor.
    add(0, boxed([5.0, 5.0, 0.0], [30.0, 30.0, 40.0]));
    add(1, ball([58.0, 22.0, 18.0], 18.0));
    add(0, boxed([78.0, 4.0, 0.0], [18.0, 35.0, 62.0]));
    add(1, ball([19.0, 54.0, 14.0], 14.0));
    add(0, boxed([38.0, 44.0, 0.0], [36.0, 24.0, 28.0]));
    add(1, ball([87.0, 56.0, 11.0], 11.0));
    add(0, boxed([4.0, 72.0, 0.0], [26.0, 22.0, 72.0]));
    add(1, ball([49.0, 84.0, 13.0], 13.0));
    add(0, boxed([68.0, 72.0, 0.0], [28.0, 24.0, 45.0]));
    // Upper layer, resting on the parts below.
    add(1, ball([20.0, 20.0, 55.0], 15.0));
    add(0, boxed([41.0, 46.0, 28.0], [30.0, 20.0, 34.0]));
    add(1, ball([58.0, 22.0, 48.0], 12.0));
    // A box turned 30° about Z around its own centre line.
    let turned = m::mul(&placement([82.0, 84.0, 45.0], 30.0, [1.0, 1.0, 1.0]), &boxed([-9.0, -9.0, 0.0], [18.0, 18.0, 32.0]));
    add(0, turned);
    Scene { meshes: vec![cube, sphere], items, build_volume_mm: [100.0, 100.0, 100.0] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pick::valid_triangles;

    /// Signed volume is positive when the winding is outward.
    fn signed_volume(mesh: &DisplayMesh) -> f32 {
        valid_triangles(mesh)
            .map(|t| {
                let p = &mesh.positions;
                m::dot(p[t[0] as usize], m::cross(p[t[1] as usize], p[t[2] as usize])) / 6.0
            })
            .sum()
    }

    #[test]
    fn shapes_are_closed_and_outward() {
        let c = cuboid([2.0, 3.0, 4.0]);
        assert_eq!(c.indices.len(), 36);
        assert!((signed_volume(&c) - 24.0).abs() < 1e-4);
        let s = uv_sphere(2.0, 64, 32);
        assert_eq!(s.indices.len() as u32 / 3, 2 * 64 * 31);
        let v = 4.0 / 3.0 * std::f32::consts::PI * 8.0;
        assert!((signed_volume(&s) - v).abs() < v * 0.01);
        let tiny = uv_sphere(1.0, 0, 0);
        assert!(tiny.indices.iter().all(|&i| (i as usize) < tiny.positions.len()));
    }

    #[test]
    fn demo_scene_is_inside_its_volume() {
        let s = demo_scene();
        assert_eq!(s.items.len(), 13);
        for it in &s.items {
            for p in &s.meshes[it.mesh].positions {
                let w = m::xform_point(&it.transform, *p);
                for k in 0..3 {
                    assert!(w[k] >= -1e-3 && w[k] <= s.build_volume_mm[k] + 1e-3, "item {} leaves the volume: {w:?}", it.id);
                }
            }
        }
    }
}
