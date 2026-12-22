//! The direct search must return exactly what a plain evaluation of every
//! position returns: the same free positions, the same scores, the same
//! winner, at every step of a construction.

use super::*;

/// The definition: every orientation at every position of the grid.
fn plain(st: &State, cands: &[Arc<CPart>], ctx: &Ctx, noise: Option<(u64, f32)>) -> Found {
    let g = st.g;
    let dist = distance_field(st, g[2], ctx.dmax);
    let htop = st.height();
    let mut best: Option<(f32, usize, [u16; 3], u8)> = None;
    let mut trapped = false;
    for (ci, cp) in cands.iter().enumerate() {
        if (0..3).any(|a| cp.dims[a] > g[a]) {
            continue;
        }
        let cells = cp.mask.cells();
        for z in 0..=g[2] - cp.dims[2] {
            for y in 0..=g[1] - cp.dims[1] {
                for x in 0..=g[0] - cp.dims[0] {
                    let q = [x as u16, y as u16, z as u16];
                    if !st.free_exact(cp, q) {
                        continue;
                    }
                    let sum: u32 = cells.iter().map(|c| dist[st.idx(x + c[0] as usize, y + c[1] as usize, z + c[2] as usize)] as u32).sum();
                    let mut s = sum as f32 * (1.0 / cp.ncells as f32) + ctx.zterm(g[2], htop, z + cp.dims[2]);
                    if let Some((seed, amp)) = noise {
                        s += amp * hash01(seed ^ ((ci as u64) << 40) ^ st.idx(x, y, z) as u64);
                    }
                    let Some(esc) = st.escape(cp, q) else {
                        trapped = true;
                        continue;
                    };
                    if best.is_none_or(|b| s < b.0) {
                        best = Some((s, ci, q, esc));
                    }
                }
            }
        }
    }
    match best {
        Some((_, ci, q, esc)) => Found::At(ci, q, Exit::Straight(esc)),
        None if trapped => Found::NotRemovable,
        None => Found::NoSpace,
    }
}

fn same(a: &Found, b: &Found) -> bool {
    match (a, b) {
        (Found::At(c, q, Exit::Straight(e)), Found::At(c2, q2, Exit::Straight(e2))) => (c, q, e) == (c2, q2, e2),
        (Found::NoSpace, Found::NoSpace) | (Found::NotRemovable, Found::NotRemovable) => true,
        _ => false,
    }
}

fn below(r: &mut Rng, n: usize) -> usize {
    (r.next() % n as u64) as usize
}

/// A random mask that touches all six sides of its box: a block with a bite
/// taken out, a shell, a cross of bars, or scattered cells.
fn random_mask(r: &mut Rng, max: usize) -> Bits3 {
    loop {
        let d = [1 + below(r, max), 1 + below(r, max), 1 + below(r, max)];
        let kind = below(r, 4);
        let cut = [below(r, d[0]), below(r, d[1]), below(r, d[2])];
        let mut m = Bits3::new(d);
        for z in 0..d[2] {
            for y in 0..d[1] {
                for x in 0..d[0] {
                    let on = match kind {
                        0 => x <= cut[0] || y <= cut[1] || z <= cut[2],
                        1 => x == 0 || x + 1 == d[0] || y == 0 || y + 1 == d[1] || z == 0,
                        2 => (x == cut[0]) as u8 + (y == cut[1]) as u8 + (z == cut[2]) as u8 >= 2,
                        _ => r.next() % 3 == 0,
                    };
                    if on {
                        m.set(x, y, z);
                    }
                }
            }
        }
        let c = m.cells();
        if (0..3).all(|a| c.iter().any(|p| p[a] == 0) && c.iter().any(|p| p[a] as usize + 1 == d[a])) {
            return m;
        }
    }
}

fn context(dmax: u8, gz: usize, direct: usize) -> Ctx {
    Ctx {
        geo: Geometry { k: 1, cell_nm: 1, origin: 0, g: [1; 3] },
        zcap: gz,
        max_moves: 1,
        plans: Mutex::new(HashMap::new()),
        mask_specs: Mutex::new((0, HashMap::new())),
        bufs: Mutex::new(Vec::new()),
        p_height: 12.0 * gz as f32,
        w_growth: 6.0,
        dmax,
        keep_per_orientation: 24,
        proximity_orientations: 0,
        spectrum_cache_bytes: 0,
        direct: Some(direct),
    }
}

fn compare(seed: u64, g: [usize; 3], max: usize, elem: CoarseElement, dmax: u8, noisy: bool) -> (usize, usize) {
    let mut r = Rng(seed);
    let clear = clear_radius(&elem);
    let ctx = context(dmax, g[2], max);
    let mut st = State::new(g);
    let (mut placed, mut refused) = (0, 0);
    for round in 0..14u32 {
        let cands: Vec<Arc<CPart>> = (0..1 + below(&mut r, 4))
            .map(|i| {
                let mut cp = CPart::new(i as u16, Arc::new(random_mask(&mut r, max)), &elem);
                cp.shape = Some(Shape::new(&cp.mask, clear, dmax));
                Arc::new(cp)
            })
            .collect();
        let noise = noisy.then(|| (r.next(), 0.35));
        let mut scans = Vec::new();
        for copy in 0..5u32 {
            let want = plain(&st, &cands, &ctx, noise);
            let got = find_direct(&mut st, &cands, &ctx, noise, max, &mut scans);
            assert!(same(&want, &got), "seed {seed}, round {round}, copy {copy}");
            match got {
                Found::At(ci, q, exit) => {
                    st.place_exit(round * 8 + copy, &cands[ci], q, exit);
                    placed += 1;
                }
                _ => {
                    refused += 1;
                    break;
                }
            }
        }
        // Now and then lift a few parts, as the improvement search does.
        if round % 4 == 3 {
            for _ in 0..3.min(st.placed.len()) {
                st.remove(below(&mut r, st.placed.len()));
            }
        }
    }
    (placed, refused)
}

#[test]
fn direct_search_equals_the_plain_evaluation() {
    let cube = |cube, cross| CoarseElement::CubeCross { cube, cross };
    let (mut placed, mut refused) = (0, 0);
    let cases = [
        ([24, 20, 30], 7, cube(1, 1), 12),
        ([70, 14, 16], 9, cube(2, 2), 6),
        ([64, 9, 20], 6, cube(0, 0), 12),
        ([13, 30, 12], 8, cube(1, 3), 4),
        ([130, 8, 9], 7, cube(2, 2), 20),
        ([90, 9, 8], 70, cube(1, 1), 12),
        ([15, 15, 11], 6, CoarseElement::Offsets(vec![[0, 0, 0], [1, 0, 0], [-1, 0, 0], [0, 0, 2], [0, 0, -2]]), 12),
    ];
    for (i, (g, max, elem, dmax)) in cases.into_iter().enumerate() {
        for s in 0..4u64 {
            let (p, f) = compare(1000 * i as u64 + s, g, max, elem.clone(), dmax, s % 2 == 1);
            placed += p;
            refused += f;
        }
    }
    // the comparison must have seen both outcomes, many times
    eprintln!("{placed} placements and {refused} refusals compared");
    assert!(placed > 300 && refused > 30);
}

#[test]
fn the_fields_after_local_updates_equal_fields_built_afresh() {
    let elem = CoarseElement::CubeCross { cube: 2, cross: 3 };
    let mut r = Rng(5);
    let g = [75, 22, 26];
    let ctx = context(12, g[2], 9);
    let mut st = State::new(g);
    for i in 0..12 {
        let mut cp = CPart::new(0, Arc::new(random_mask(&mut r, 9)), &elem);
        cp.shape = Some(Shape::new(&cp.mask, 2, 12));
        let cands = [Arc::new(cp)];
        if let Found::At(ci, q, esc) = find_direct(&mut st, &cands, &ctx, None, 9, &mut Vec::new()) {
            st.place_exit(i, &cands[ci], q, esc);
        }
        let mut fresh = Fields::build(g, &st.keep, &st.occ, 12, 9);
        fresh.changes = st.fields.as_ref().unwrap().changes.clone();
        assert!(**st.fields.as_ref().unwrap() == fresh, "after part {i}");
    }
    assert!(st.placed.len() > 6);
}

#[test]
fn the_plan_refines_the_grid_only_as_far_as_it_pays_and_fits() {
    let profile = pn_model::PrinterProfile::builtin();
    let plan = |build: f64, copies: u32, time: f64| -> (Geometry, u8) {
        let mut p = Params::from_profile(&profile);
        p.voxel_size_um = 100;
        p.build_volume_mm = [build; 3];
        p.time_budget_s = time;
        p.tuning.local_update = true;
        let e = 3_000_000;
        let v = vec![[0, 0, 0], [e, 0, 0], [e, e, 0], [0, e, 0], [0, 0, e], [e, 0, e], [e, e, e], [0, e, e]];
        let t = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
        let mut part = pn_model::PartEntry::new("cube", pn_model::Mesh { vertices: v, triangles: t }, Default::default());
        part.quantity = copies;
        let job = Job { parts: vec![part] };
        assert!(use_direct(&job, &p));
        let q = plan_direct(&job, &p);
        (choose_geometry(&q), q.tuning.distance_cap)
    };
    // 0.5 mm cells become 0.2 mm; the distance cap stays 6 mm
    let (geo, cap) = plan(100.0, 1000, 300.0);
    assert_eq!((geo.k, cap), (2, 30));
    // cells are never finer than a tenth of the gap
    assert_eq!(plan(40.0, 1000, 300.0).0.k, 2);
    // and the grid stays coarser when there is no time for a fine one
    assert!(plan(100.0, 20_000, 5.0).0.k > 2);
}
