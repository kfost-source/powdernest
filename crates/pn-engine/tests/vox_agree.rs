//! The packer's voxelizer and the verifier's voxelizer are written
//! independently. They must agree bit for bit.

use pn_engine::vox::Solid;
use pn_model::Mesh;
use pn_verify::Shape;

const UM: i32 = 1000;

fn quad(t: &mut Vec<[u32; 3]>, a: u32, b: u32, c: u32, d: u32) {
    t.push([a, b, c]);
    t.push([a, c, d]);
}

fn box_mesh(sx: i32, sy: i32, sz: i32) -> Mesh {
    let vertices = vec![[0, 0, 0], [sx, 0, 0], [sx, sy, 0], [0, sy, 0], [0, 0, sz], [sx, 0, sz], [sx, sy, sz], [0, sy, sz]];
    let mut t = Vec::new();
    quad(&mut t, 0, 3, 2, 1);
    quad(&mut t, 4, 5, 6, 7);
    quad(&mut t, 0, 1, 5, 4);
    quad(&mut t, 1, 2, 6, 5);
    quad(&mut t, 2, 3, 7, 6);
    quad(&mut t, 3, 0, 4, 7);
    Mesh { vertices, triangles: t }
}

fn ring_mesh(s: i32, w: i32, h: i32) -> Mesh {
    let o = [[0, 0], [s, 0], [s, s], [0, s]];
    let n = [[w, w], [s - w, w], [s - w, s - w], [w, s - w]];
    let mut v = Vec::new();
    for z in [0, h] {
        for p in o {
            v.push([p[0], p[1], z]);
        }
    }
    for z in [0, h] {
        for p in n {
            v.push([p[0], p[1], z]);
        }
    }
    let mut t = Vec::new();
    for i in 0..4u32 {
        let j = (i + 1) % 4;
        quad(&mut t, 4 + i, 4 + j, 12 + j, 12 + i);
        quad(&mut t, i, 8 + i, 8 + j, j);
        quad(&mut t, i, j, 4 + j, 4 + i);
        quad(&mut t, 8 + j, 8 + i, 12 + i, 12 + j);
    }
    Mesh { vertices: v, triangles: t }
}

fn tetra(seed: u64) -> Mesh {
    let mut s = seed | 1;
    let mut r = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s % 3_000_000) as i32
    };
    loop {
        let v: Vec<[i32; 3]> = (0..4).map(|_| [r(), r(), r()]).collect();
        let mut m = Mesh { vertices: v, triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]] };
        let vol = m.signed_volume6();
        if vol == 0 {
            continue;
        }
        if vol < 0 {
            for t in m.triangles.iter_mut() {
                t.swap(1, 2);
            }
        }
        return m;
    }
}

/// Two tetrahedra sharing a region: a union of overlapping shells.
fn two_shells(seed: u64) -> Mesh {
    let a = tetra(seed);
    let b = tetra(seed.wrapping_mul(31) + 7);
    let mut m = a.clone();
    let off = m.vertices.len() as u32;
    m.vertices.extend(b.vertices.iter().map(|p| [p[0] + 200_000, p[1], p[2] + 100_000]));
    m.triangles.extend(b.triangles.iter().map(|t| [t[0] + off, t[1] + off, t[2] + off]));
    m
}

fn compare(mesh: &Mesh, rot: u16, cell: i64, what: &str) {
    let ours = Solid::new(mesh, rot);
    let shape = Shape::new(mesh, rot, cell);
    let lvl = shape.level(1);
    let d = ours.dims(cell);
    assert_eq!(d, lvl.dims, "{what}: dims");
    // whole part with a margin of two cells on every side
    let dims = [d[0] as usize + 4, d[1] as usize + 4, d[2] as usize + 4];
    let a = ours.voxelize(cell, [-2, -2, -2], dims);
    let b = lvl.extract(&shape.solid, [-2, -2, -2], dims);
    assert!(a.any(), "{what}: empty");
    let mut diff = 0;
    for z in 0..dims[2] {
        for y in 0..dims[1] {
            for x in 0..dims[0] {
                if a.get(x, y, z) != b.get(x, y, z) {
                    diff += 1;
                    if diff < 5 {
                        eprintln!("{what}: rot {rot} cell {cell}: differ at {x},{y},{z}: engine {} verifier {}", a.get(x, y, z), b.get(x, y, z));
                    }
                }
            }
        }
    }
    assert_eq!(diff, 0, "{what}: rot {rot} cell {cell}: {diff} cells differ");
    // an interior window must equal the same cells of the full grid
    if d[0] > 6 && d[1] > 6 && d[2] > 6 {
        let o = [d[0] / 3, d[1] / 4, d[2] / 2];
        let wd = [(d[0] - o[0]).min(70) as usize, (d[1] - o[1]).min(9) as usize, (d[2] - o[2]).min(11) as usize];
        let w = ours.voxelize(cell, o, wd);
        for z in 0..wd[2] {
            for y in 0..wd[1] {
                for x in 0..wd[0] {
                    assert_eq!(
                        w.get(x, y, z),
                        a.get(x + o[0] as usize + 2, y + o[1] as usize + 2, z + o[2] as usize + 2),
                        "{what}: window cell {x},{y},{z}"
                    );
                }
            }
        }
    }
}

#[test]
fn agree_on_boxes_rings_and_tetrahedra() {
    let shapes: Vec<(&str, Mesh)> = vec![
        ("aligned box", box_mesh(2_000 * UM, 1_500 * UM, 1_000 * UM)),
        ("odd box", box_mesh(1_733 * UM + 7, 911 * UM + 3, 2_207 * UM + 1)),
        ("ring", ring_mesh(3_000 * UM, 600 * UM, 700 * UM)),
        ("thin plate", box_mesh(3_000 * UM, 3_000 * UM, 40 * UM)),
        ("needle", box_mesh(30 * UM, 30 * UM, 3_000 * UM)),
    ];
    for (name, mesh) in &shapes {
        for rot in [0u16, 5, 13, 23, 27, 44, 60] {
            for cell in [50_000i64, 100_000, 137_000, 400_000] {
                compare(mesh, rot, cell, name);
            }
        }
    }
}

#[test]
fn agree_on_random_tetrahedra_and_overlapping_shells() {
    for seed in 1..40u64 {
        let m = tetra(seed * 7919);
        let rot = (seed % 24) as u16;
        compare(&m, rot, 90_000, "tetra");
        compare(&m, (24 + seed % 30) as u16, 61_000, "tetra fine rotation");
        if seed % 4 == 0 {
            compare(&two_shells(seed), rot, 110_000, "two shells");
        }
    }
}
