//! Known-answer and brute-force tests for the verifier.
//!
//! The verifier is the oracle for the rest of the system, so it is itself
//! checked here against (1) hand-computed cases from the brief and (2) a
//! brute-force evaluation of the definitions on small random layouts.

use pn_model::*;
use pn_verify::spacing::{forbidden, pair_hits, Element};
use pn_verify::*;
use std::sync::Arc;

const UM: i32 = 1000; // nm

fn quad(t: &mut Vec<[u32; 3]>, a: u32, b: u32, c: u32, d: u32) {
    t.push([a, b, c]);
    t.push([a, c, d]);
}

/// Axis-aligned box with its minimum corner at the origin (sizes in nm).
fn box_mesh(sx: i32, sy: i32, sz: i32) -> Mesh {
    let vertices = vec![
        [0, 0, 0], [sx, 0, 0], [sx, sy, 0], [0, sy, 0],
        [0, 0, sz], [sx, 0, sz], [sx, sy, sz], [0, sy, sz],
    ];
    let mut t = Vec::new();
    quad(&mut t, 0, 3, 2, 1); // bottom
    quad(&mut t, 4, 5, 6, 7); // top
    quad(&mut t, 0, 1, 5, 4);
    quad(&mut t, 1, 2, 6, 5);
    quad(&mut t, 2, 3, 7, 6);
    quad(&mut t, 3, 0, 4, 7);
    let m = Mesh { vertices, triangles: t };
    assert!(m.check_closed_oriented().is_ok() && m.signed_volume6() > 0);
    m
}

/// Square ring lying in the XY plane: outer size s, wall width w, height h.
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
    // indices: outer bottom 0..4, outer top 4..8, inner bottom 8..12, inner top 12..16
    let mut t = Vec::new();
    for i in 0..4u32 {
        let j = (i + 1) % 4;
        quad(&mut t, 4 + i, 4 + j, 12 + j, 12 + i); // top
        quad(&mut t, i, 8 + i, 8 + j, j); // bottom
        quad(&mut t, i, j, 4 + j, 4 + i); // outer wall
        quad(&mut t, 8 + j, 8 + i, 12 + i, 12 + j); // inner wall
    }
    let m = Mesh { vertices: v, triangles: t };
    assert!(m.check_closed_oriented().is_ok(), "{:?}", m.check_closed_oriented());
    assert!(m.signed_volume6() > 0);
    m
}

/// Open cup: outer s × s × h, wall width w, floor thickness f, open at +Z.
fn cup_mesh(s: i32, w: i32, h: i32, f: i32) -> Mesh {
    let o = [[0, 0], [s, 0], [s, s], [0, s]];
    let n = [[w, w], [s - w, w], [s - w, s - w], [w, s - w]];
    let mut v = Vec::new();
    for p in o {
        v.push([p[0], p[1], 0]);
    } // 0..4 outer bottom
    for p in o {
        v.push([p[0], p[1], h]);
    } // 4..8 outer top
    for p in n {
        v.push([p[0], p[1], h]);
    } // 8..12 inner top
    for p in n {
        v.push([p[0], p[1], f]);
    } // 12..16 pocket floor
    let mut t = Vec::new();
    quad(&mut t, 0, 3, 2, 1); // bottom
    quad(&mut t, 12, 13, 14, 15); // pocket floor
    for i in 0..4u32 {
        let j = (i + 1) % 4;
        quad(&mut t, i, j, 4 + j, 4 + i); // outer wall
        quad(&mut t, 4 + i, 4 + j, 8 + j, 8 + i); // rim
        quad(&mut t, 12 + j, 12 + i, 8 + i, 8 + j); // inner wall
    }
    let m = Mesh { vertices: v, triangles: t };
    assert!(m.check_closed_oriented().is_ok(), "{:?}", m.check_closed_oriented());
    assert!(m.signed_volume6() > 0);
    m
}

fn tetra_mesh() -> Mesh {
    let m = Mesh {
        vertices: vec![[130_123, 70_011, 0], [2_950_017, 410_500, 333_333], [900_000, 2_700_001, 150_077], [1_400_000, 1_100_000, 2_812_345], [0, 0, 100], [0, 0, 100]],
        triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]],
    };
    // keep only the four used vertices but leave the bounding box from them
    let m = Mesh { vertices: m.vertices[..4].to_vec(), triangles: m.triangles };
    assert!(m.check_closed_oriented().is_ok() && m.signed_volume6() > 0);
    m
}

fn params(voxel_um: u32, build_mm: f64, gl: u32, gd: u32, margin: u32) -> Params {
    let mut p = Params::from_profile(&PrinterProfile::builtin());
    p.voxel_size_um = voxel_um;
    p.build_volume_mm = [build_mm; 3];
    p.gap_linear_voxels = gl;
    p.gap_diagonal_voxels = gd;
    p.wall_margin_voxels = margin;
    p
}

fn job(meshes: Vec<(&str, Mesh)>) -> Job {
    Job { parts: meshes.into_iter().map(|(n, m)| PartEntry::new(n, m, ImportReport::default())).collect() }
}

fn place(part: u32, rot: u16, t: [i32; 3]) -> Placement {
    Placement { part, copy: 0, rotation: rot, translation: t }
}

fn run(job: &Job, p: &Params, placements: Vec<Placement>) -> VerifyReport {
    let layout = Layout { placements, unplaced: vec![] };
    verify(job, p, &layout, &VerifyOptions::default())
}

fn inst(mesh: &Mesh, rot: u16, voxel_nm: i64, t: [i64; 3]) -> Inst {
    let shape = Arc::new(Shape::new(mesh, rot, voxel_nm));
    let dims = shape.solid.dims(voxel_nm);
    Inst { part: 0, copy: 0, shape, t, dims }
}

fn voxels(i: &Inst) -> Vec<[i64; 3]> {
    let d = [i.dims[0] as usize, i.dims[1] as usize, i.dims[2] as usize];
    let v = i.cells(1, [0, 0, 0], d);
    let mut out = Vec::new();
    v.for_each_set(|x, y, z| out.push([i.t[0] + x as i64, i.t[1] + y as i64, i.t[2] + z as i64]));
    out
}

// ---------------------------------------------------------------- voxelizer

#[test]
fn ten_mm_cube_at_50_um_is_exactly_200_voxels() {
    let m = box_mesh(10_000 * UM, 10_000 * UM, 10_000 * UM);
    let i = inst(&m, 0, 50_000, [0, 0, 0]);
    assert_eq!(i.dims, [200, 200, 200]);
    let v = i.cells(1, [-2, -2, -2], [204, 204, 204]);
    assert_eq!(v.count(), 200 * 200 * 200);
    assert!(!v.get(1, 100, 100) && v.get(2, 100, 100) && v.get(201, 2, 2) && !v.get(202, 2, 2));
}

#[test]
fn voxelizer_matches_the_definition_cell_by_cell() {
    let shapes: Vec<(Mesh, u16)> = vec![
        (tetra_mesh(), 0),
        (tetra_mesh(), 7),
        (ring_mesh(2_000 * UM, 450 * UM, 620 * UM), 0),
        (cup_mesh(2_000 * UM, 300 * UM, 1_700 * UM, 250 * UM), 5),
        (box_mesh(1_730 * UM, 900 * UM, 2_210 * UM), 30), // a 45 degree rotation
        (ring_mesh(2_000 * UM, 450 * UM, 620 * UM), 41),
    ];
    for (mesh, rot) in &shapes {
        for &voxel in &[100_000i64, 70_000] {
            let shape = Shape::new(mesh, *rot, voxel);
            let lvl = shape.level(1);
            let d = lvl.dims;
            let v = lvl.extract(&shape.solid, [-1, -1, -1], [d[0] as usize + 2, d[1] as usize + 2, d[2] as usize + 2]);
            let mut n = 0u64;
            for z in -1..=d[2] {
                for y in -1..=d[1] {
                    for x in -1..=d[0] {
                        let want = lvl.cell_reference(&shape.solid, [x, y, z]);
                        let got = v.get((x + 1) as usize, (y + 1) as usize, (z + 1) as usize);
                        assert_eq!(got, want, "rot {rot} voxel {voxel} cell {x},{y},{z}");
                        n += want as u64;
                    }
                }
            }
            assert!(n > 0);
        }
    }
}

#[test]
fn coarse_levels_are_exactly_the_coarsening_of_the_print_level() {
    for (mesh, rot) in [(tetra_mesh(), 3u16), (cup_mesh(4_000 * UM, 500 * UM, 3_500 * UM, 400 * UM), 0), (ring_mesh(4_100 * UM, 700 * UM, 950 * UM), 29)] {
        let voxel = 20_000i64;
        let shape = Shape::new(&mesh, rot, voxel);
        let fine = shape.level(1);
        let d = fine.dims;
        let f = fine.extract(&shape.solid, [0, 0, 0], [d[0] as usize, d[1] as usize, d[2] as usize]);
        for m in [8i64, 64] {
            let lvl = shape.level(m);
            let cd = lvl.dims;
            let c = lvl.extract(&shape.solid, [0, 0, 0], [cd[0] as usize, cd[1] as usize, cd[2] as usize]);
            let mut want = pn_verify::bitvol::BitVol::new(cd[0] as usize, cd[1] as usize, cd[2] as usize);
            f.for_each_set(|x, y, z| want.set(x / m as usize, y / m as usize, z / m as usize));
            assert!(c == want, "level {m} differs from the coarsened print level (rot {rot})");
        }
    }
}

// ------------------------------------------------------- spacing, known answers

fn cube_voxels(n: i32, voxel_um: i32) -> Mesh {
    box_mesh(n * voxel_um * UM, n * voxel_um * UM, n * voxel_um * UM)
}

#[test]
fn face_to_face_exactly_at_the_linear_gap() {
    // gap_linear governs when it is the larger gap
    let (gl, gd) = (7u32, 4u32);
    let p = params(50, 5.0, gl, gd, 0); // 100 voxels per axis
    let j = job(vec![("a", cube_voxels(20, 50)), ("b", cube_voxels(20, 50))]);
    let at = |k: i32| run(&j, &p, vec![place(0, 0, [5, 5, 5]), place(1, 0, [5 + 20 + k, 5, 5])]);
    let ok = at(gl as i32);
    assert!(ok.pass, "{:?}", ok.violations);
    assert_eq!(ok.min_gap_linear, Some(gl));
    let bad = at(gl as i32 - 1);
    assert!(!bad.pass && !bad.spacing_ok && bad.containment_ok);
    assert!(bad.violations[0].message.contains("linear gap"));
    // along Y and Z as well
    for axis in 1..3 {
        for (k, want) in [(gl as i32, true), (gl as i32 - 1, false)] {
            let mut t = [5, 5, 5];
            t[axis] += 20 + k;
            assert_eq!(run(&j, &p, vec![place(0, 0, [5, 5, 5]), place(1, 0, t)]).pass, want);
        }
    }
    // touching faces are an error unless both gaps are zero
    assert!(!at(0).pass);
    let p0 = params(50, 5.0, 0, 0, 0);
    let r = run(&j, &p0, vec![place(0, 0, [5, 5, 5]), place(1, 0, [25, 5, 5])]);
    assert!(r.pass, "{:?}", r.violations);
    assert_eq!(r.min_gap_linear, Some(0));
    // and overlap is always an error
    let r = run(&j, &p0, vec![place(0, 0, [5, 5, 5]), place(1, 0, [24, 5, 5])]);
    assert!(!r.pass && r.violations[0].message.contains("overlap"));
}

#[test]
fn edge_and_corner_diagonal_exactly_at_the_diagonal_gap() {
    let (gl, gd) = (3u32, 6u32);
    let p = params(50, 5.0, gl, gd, 0);
    let j = job(vec![("a", cube_voxels(20, 50)), ("b", cube_voxels(20, 50))]);
    // edge-diagonal: nearest voxels differ by (k+1, k+1, 0)
    let edge = |k: i32| run(&j, &p, vec![place(0, 0, [5, 5, 5]), place(1, 0, [25 + k, 25 + k, 5])]);
    let ok = edge(gd as i32);
    assert!(ok.pass, "{:?}", ok.violations);
    assert_eq!(ok.min_gap_diagonal, Some(gd));
    assert_eq!(ok.min_gap_linear, None, "no two voxels share an axis line");
    let bad = edge(gd as i32 - 1);
    assert!(!bad.pass && bad.violations[0].message.contains("diagonal gap"));
    // corner-diagonal: nearest voxels differ by (k+1, k+1, k+1)
    let corner = |k: i32| run(&j, &p, vec![place(0, 0, [5, 5, 5]), place(1, 0, [25 + k, 25 + k, 25 + k])]);
    assert!(corner(gd as i32).pass);
    assert!(!corner(gd as i32 - 1).pass);
    // oblique approach with unequal offsets: the largest component decides
    let oblique = |kx: i32, ky: i32| run(&j, &p, vec![place(0, 0, [5, 5, 5]), place(1, 0, [25 + kx, 25 + ky, 5])]);
    assert!(oblique(gd as i32, 0).pass, "offset (gd+1, 1) is allowed");
    assert!(!oblique(gd as i32 - 1, 0).pass, "offset (gd, 1) is not");
}

#[test]
fn numbered_rules_are_authoritative_when_diagonal_exceeds_linear() {
    // Decision 2. With gap_diagonal > gap_linear:
    let (gl, gd) = (2u32, 6u32);
    let p = params(50, 5.0, gl, gd, 0);
    // (a) two one-voxel-wide rods end to end only ever form on-axis pairs,
    //     so the linear gap alone applies (the dilation form would forbid it).
    let rod = box_mesh(50 * UM, 50 * UM, 1_000 * UM);
    let j = job(vec![("rod a", rod.clone()), ("rod b", rod)]);
    let at = |k: i32| run(&j, &p, vec![place(0, 0, [40, 40, 5]), place(1, 0, [40, 40, 25 + k])]);
    let r = at(gl as i32);
    assert!(r.pass, "{:?}", r.violations);
    assert_eq!(r.min_gap_linear, Some(gl));
    assert!(!at(gl as i32 - 1).pass);
    // (b) two flat faces always contain off-axis voxel pairs, so they are
    //     held apart by the diagonal gap.
    let j = job(vec![("a", cube_voxels(20, 50)), ("b", cube_voxels(20, 50))]);
    let at = |k: i32| run(&j, &p, vec![place(0, 0, [5, 5, 5]), place(1, 0, [25 + k, 5, 5])]);
    assert!(at(gd as i32).pass);
    let r = at(gd as i32 - 1);
    assert!(!r.pass && r.violations[0].message.contains("diagonal gap"), "{:?}", r.violations);
}

#[test]
fn walls_floor_and_top_respect_the_margin() {
    let margin = 6u32;
    let p = params(50, 5.0, 2, 2, margin); // 100 voxels
    let j = job(vec![("a", cube_voxels(20, 50))]);
    let m = margin as i32;
    assert!(run(&j, &p, vec![place(0, 0, [m, m, m])]).pass);
    assert!(run(&j, &p, vec![place(0, 0, [100 - m - 20, 100 - m - 20, 100 - m - 20])]).pass);
    for axis in 0..3 {
        let mut lo = [m, m, m];
        lo[axis] -= 1;
        let r = run(&j, &p, vec![place(0, 0, lo)]);
        assert!(!r.pass && !r.containment_ok && r.spacing_ok, "low side axis {axis}");
        let mut hi = [m, m, m];
        hi[axis] = 100 - m - 20 + 1;
        let r = run(&j, &p, vec![place(0, 0, hi)]);
        assert!(!r.pass && !r.containment_ok, "high side axis {axis}");
    }
    // zero margin: flush against every wall is fine, one voxel outside is not
    let p0 = params(50, 5.0, 2, 2, 0);
    assert!(run(&j, &p0, vec![place(0, 0, [0, 0, 0])]).pass);
    assert!(run(&j, &p0, vec![place(0, 0, [80, 80, 80])]).pass);
    assert!(!run(&j, &p0, vec![place(0, 0, [81, 0, 0])]).pass);
    assert!(!run(&j, &p0, vec![place(0, 0, [0, 0, -1])]).pass);
    assert_eq!(run(&j, &p0, vec![place(0, 0, [3, 4, 50])]).height_voxels, 70);
}

// ------------------------------------------------------------ removability

fn rot_mapping_z_to_y() -> u16 {
    (0..24u16)
        .find(|&r| {
            let m = rotation_matrix(r);
            m[1][2].abs() == 1.0 && m[0][0] == 1.0
        })
        .expect("a rotation taking Z to Y while keeping X")
}

#[test]
fn linked_rings_are_rejected_and_separate_rings_accepted() {
    // 100 µm voxels; rings are 40 voxels across with 8-voxel walls.
    let p = params(100, 8.0, 5, 5, 0);
    let ring = ring_mesh(4_000 * UM, 800 * UM, 800 * UM);
    let j = job(vec![("ring a", ring.clone()), ("ring b", ring)]);
    let r = rot_mapping_z_to_y();
    // Ring a lies flat at z 20..28. Ring b stands upright with one bar
    // through a's hole: every clearance is 8 voxels, so spacing passes.
    let linked = run(&j, &p, vec![place(0, 0, [0, 0, 20]), place(1, r, [16, 16, 4])]);
    assert!(linked.spacing_ok && linked.containment_ok, "rot {r} {:?} {:?}", rotation_matrix(r), linked.violations);
    assert!(!linked.removability_ok && !linked.pass);
    assert!(linked.violations.iter().any(|v| v.check == "removability" && v.message.contains("ring a")));
    assert_eq!(linked.min_gap_linear, Some(8));
    // The same two rings side by side are fine.
    let apart = run(&j, &p, vec![place(0, 0, [0, 0, 20]), place(1, r, [16, 50, 4])]);
    assert!(apart.pass, "{:?}", apart.violations);
    assert_eq!(apart.removal_order.len(), 2);
    // A ring threaded onto a straight rod slides off: not linked.
    let rod = box_mesh(800 * UM, 800 * UM, 6_000 * UM);
    let j2 = job(vec![("ring", ring_mesh(4_000 * UM, 800 * UM, 800 * UM)), ("rod", rod)]);
    let threaded = run(&j2, &p, vec![place(0, 0, [0, 0, 20]), place(1, 0, [16, 16, 2])]);
    assert!(threaded.pass, "{:?}", threaded.violations);
}

#[test]
fn part_resting_in_an_open_cup_is_accepted() {
    let p = params(100, 8.0, 3, 3, 0);
    // cup 50 voxels across, 5-voxel walls and floor, 40 tall; cube 20 voxels
    let cup = cup_mesh(5_000 * UM, 500 * UM, 4_000 * UM, 500 * UM);
    let cube = cube_voxels(20, 100);
    let j = job(vec![("cup", cup), ("cube", cube.clone()), ("lid", box_mesh(5_000 * UM, 5_000 * UM, 500 * UM))]);
    let mut l = Layout { placements: vec![place(0, 0, [2, 2, 2]), place(1, 0, [17, 17, 12])], unplaced: vec![] };
    l.unplaced.push(UnplacedPart { part: 2, copy: 0, reason: UnplacedReason::NoSpace, detail: String::new() });
    let r = verify(&j, &p, &l, &VerifyOptions::default());
    assert!(r.pass, "{:?}", r.violations);
    let cube_step = r.removal_order.iter().find(|s| s.part == 1).unwrap();
    assert_eq!(cube_step.direction, "+Z");
    // With a lid over the opening everything still comes apart: lid first.
    let r = run(&j, &p, vec![place(0, 0, [2, 2, 2]), place(1, 0, [17, 17, 12]), place(2, 0, [2, 2, 47])]);
    assert!(r.pass, "{:?}", r.violations);
    let pos = |part: u32| r.removal_order.iter().position(|s| s.part == part).unwrap();
    assert!(pos(2) < pos(1), "the lid must leave before the cube");
    // Upside-down cup over the cube, sitting on nothing: cube leaves downward.
    let flip = (0..24u16).find(|&r| rotation_matrix(r)[2][2] == -1.0 && rotation_matrix(r)[0][0] == 1.0).unwrap();
    let r = run(&j, &p, vec![place(0, flip, [2, 2, 10]), place(1, 0, [17, 17, 12]), place(2, 0, [2, 2, 60])]);
    assert!(r.pass, "{:?}", r.violations);
    let cube_step = r.removal_order.iter().find(|s| s.part == 1).unwrap();
    assert_eq!(cube_step.direction, "-Z", "under an inverted cup the cube can only drop out");
}

// --------------------------------------------------------------- bookkeeping

#[test]
fn bookkeeping_errors_are_caught() {
    let p = params(50, 5.0, 2, 2, 0);
    let mut j = job(vec![("a", cube_voxels(10, 50))]);
    j.parts[0].quantity = 2;
    // missing copy
    let r = run(&j, &p, vec![place(0, 0, [0, 0, 0])]);
    assert!(!r.pass && !r.bookkeeping_ok);
    // duplicate copy
    let r = run(&j, &p, vec![place(0, 0, [0, 0, 0]), place(0, 0, [50, 0, 0])]);
    assert!(!r.pass && !r.bookkeeping_ok);
    // unknown part
    let r = run(&j, &p, vec![place(3, 0, [0, 0, 0])]);
    assert!(!r.pass && !r.bookkeeping_ok);
    // rotation outside the allowed set
    let mut pn = p.clone();
    pn.rotation_mode = RotationMode::None;
    let two = vec![place(0, 5, [0, 0, 0]), Placement { part: 0, copy: 1, rotation: 0, translation: [50, 0, 0] }];
    assert!(!run(&j, &pn, two.clone()).pass);
    assert!(run(&j, &p, two).pass);
}

// ------------------------------------------------- brute force cross-checks

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next() % (hi - lo + 1) as u64) as i64
    }
}

#[test]
fn spacing_and_blocking_agree_with_brute_force_on_random_pairs() {
    let voxel = 100_000i64;
    let meshes = [
        tetra_mesh(),
        ring_mesh(1_800 * UM, 400 * UM, 500 * UM),
        cup_mesh(1_600 * UM, 300 * UM, 1_400 * UM, 300 * UM),
        box_mesh(700 * UM, 1_300 * UM, 300 * UM),
        box_mesh(100 * UM, 100 * UM, 1_900 * UM),
    ];
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut hits = 0;
    let mut blocks = 0;
    for case in 0..160 {
        let ma = &meshes[rng.range(0, 4) as usize];
        let mb = &meshes[rng.range(0, 4) as usize];
        let (ra, rb) = (rng.range(0, 23) as u16, rng.range(0, 40) as u16);
        let a = inst(ma, ra, voxel, [40, 40, 40]);
        let tb = [40 + rng.range(-34, 34), 40 + rng.range(-34, 34), 40 + rng.range(-34, 34)];
        let b = inst(mb, rb, voxel, tb);
        let (va, vb) = (voxels(&a), voxels(&b));
        let (gl, gd) = (rng.range(0, 9), rng.range(0, 9));
        // spacing
        let mut want = false;
        let mut min_lin = i64::MAX;
        let mut min_diag = i64::MAX;
        for p in &va {
            for q in &vb {
                let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
                if forbidden(d, gl, gd) {
                    want = true;
                }
                let ad = [d[0].abs(), d[1].abs(), d[2].abs()];
                let nz = ad.iter().filter(|c| **c != 0).count();
                let mx = ad[0].max(ad[1]).max(ad[2]);
                if nz == 1 {
                    min_lin = min_lin.min(mx);
                } else if nz >= 2 {
                    min_diag = min_diag.min(mx);
                }
            }
        }
        let got = pair_hits(&a, &b, Element::rule(gl, gd));
        assert_eq!(got, want, "case {case}: gaps {gl},{gd} rot {ra},{rb} tb {tb:?}");
        assert_eq!(pair_hits(&b, &a, Element::rule(gl, gd)), want, "case {case} swapped");
        hits += want as u32;
        // the element at an exact radius reproduces the minimum distances
        if min_lin < 12 {
            assert!(pair_hits(&a, &b, Element { overlap: false, lin: min_lin, diag: 0 }), "case {case} lin");
            assert!(!pair_hits(&a, &b, Element { overlap: false, lin: min_lin - 1, diag: 0 }), "case {case} lin-1");
        }
        if min_diag < 12 {
            assert!(pair_hits(&a, &b, Element { overlap: false, lin: 0, diag: min_diag }), "case {case} diag");
            assert!(!pair_hits(&a, &b, Element { overlap: false, lin: 0, diag: min_diag - 1 }), "case {case} diag-1");
        }
        // blocking relation along each axis
        for axis in 0..3 {
            let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
            let mut top_b: std::collections::HashMap<(i64, i64), i64> = std::collections::HashMap::new();
            for q in &vb {
                let e = top_b.entry((q[u], q[w])).or_insert(i64::MIN);
                *e = (*e).max(q[axis]);
            }
            let want = va.iter().any(|p| top_b.get(&(p[u], p[w])).map(|t| *t > p[axis]).unwrap_or(false));
            assert_eq!(removal::below(&a, &b, axis), want, "case {case} axis {axis}: rot {ra},{rb} tb {tb:?}");
            blocks += want as u32;
        }
    }
    assert!(hits > 20 && hits < 150, "the random cases should exercise both outcomes ({hits})");
    assert!(blocks > 30, "{blocks}");
}

#[test]
fn blocking_is_exact_across_coarse_levels() {
    // Large parts so that the 64- and 8-voxel levels are used: a peg in a
    // pocket with one voxel of clearance all round, at 10 µm voxels.
    let voxel = 10_000i64;
    let cup = cup_mesh(6_000 * UM, 1_000 * UM, 5_000 * UM, 1_000 * UM); // 600 voxels, pocket 400 wide, 400 deep
    let peg = box_mesh(3_980 * UM, 3_980 * UM, 3_000 * UM); // 398 wide
    let a = inst(&cup, 0, voxel, [0, 0, 0]);
    let b = inst(&peg, 0, voxel, [101, 101, 101]);
    assert!(!pair_hits(&a, &b, Element::rule(0, 0)));
    assert!(!pair_hits(&a, &b, Element::rule(1, 1)), "one empty voxel all round satisfies a gap of 1");
    assert!(pair_hits(&a, &b, Element::rule(2, 0)));
    assert!(pair_hits(&a, &b, Element::rule(0, 2)));
    assert!(!removal::below(&b, &a, 2), "nothing of the cup is above the peg");
    assert!(removal::below(&a, &b, 2), "the peg is above the cup floor");
    assert!(removal::below(&b, &a, 0) && removal::below(&a, &b, 0), "walls on both sides in X");
    // Shift the peg one voxel into the wall: overlap.
    let c = inst(&peg, 0, voxel, [103, 101, 101]);
    assert!(pair_hits(&a, &c, Element::rule(0, 0)));
    // A peg hanging under the rim is blocked upward.
    let wide = box_mesh(5_000 * UM, 5_000 * UM, 500 * UM);
    let d = inst(&wide, 0, voxel, [50, 50, -60]);
    assert!(removal::below(&d, &a, 2));
    assert!(!removal::below(&a, &d, 2));
}
