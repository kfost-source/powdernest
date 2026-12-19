//! `RawMesh` -> validated, repaired lattice `Mesh`.
//!
//! The pipeline is fixed and every change it makes is counted in the
//! `ImportReport`:
//!
//! 1. snap to the 1 nm lattice and move the bounding-box minimum to the origin
//! 2. merge coincident vertices
//! 3. drop zero-area triangles
//! 4. drop duplicate triangles
//! 5. reject non-manifold edges; close small holes, reject large ones
//! 6. make the winding consistent per shell and outward
//! 7. remove shells that lie entirely inside another shell
//! 8. final closed/oriented/volume checks
//!
//! All geometry decisions use exact integer arithmetic, so the result is the
//! same on every machine.

use crate::solid::{SolidIndex, P3};
use crate::{ImportError, ImportOptions};
use pn_model::{ImportReport, Mesh, RawMesh, MAX_EXTENT_NM};
use std::collections::{HashMap, HashSet};

/// Coordinates beyond this many nanometres are refused before they are
/// converted to integers (differences must still fit in an i64).
const COORD_LIMIT_NM: f64 = 4.0e18;
/// More triangles than this cannot be indexed.
const MAX_TRIANGLES: usize = 1 << 30;
/// Work limit (point-in-triangle tests) for ear clipping all the holes of
/// one mesh; once it is spent the remaining holes are closed with fans.
const EAR_BUDGET: u64 = 100_000_000;
/// How many different fan apexes to try for one hole.
const FAN_ATTEMPTS: usize = 64;

const NONE: u32 = u32::MAX;

fn sub(a: P3, b: P3) -> [i128; 3] {
    [(a[0] - b[0]) as i128, (a[1] - b[1]) as i128, (a[2] - b[2]) as i128]
}

fn cross(u: [i128; 3], v: [i128; 3]) -> [i128; 3] {
    [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
}

fn zero_area(verts: &[P3], t: [u32; 3]) -> bool {
    let (a, b, c) = (verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize]);
    cross(sub(b, a), sub(c, a)) == [0, 0, 0]
}

/// Six times the signed volume of the tetrahedron (origin, a, b, c).
fn det6(verts: &[P3], t: [u32; 3]) -> i128 {
    let w = |i: u32| {
        let p = verts[i as usize];
        [p[0] as i128, p[1] as i128, p[2] as i128]
    };
    let (a, b, c) = (w(t[0]), w(t[1]), w(t[2]));
    let n = cross(b, c);
    a[0] * n[0] + a[1] * n[1] + a[2] * n[2]
}

fn edge_key(a: u32, b: u32) -> u64 {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    ((lo as u64) << 32) | hi as u64
}

fn sorted3(t: [u32; 3]) -> [u32; 3] {
    let mut s = t;
    s.sort_unstable();
    s
}

/// Every undirected edge with the triangle that uses it, sorted by edge.
fn build_edges(tris: &[[u32; 3]]) -> Vec<(u64, u32)> {
    let mut edges = Vec::with_capacity(tris.len() * 3);
    for (i, t) in tris.iter().enumerate() {
        for k in 0..3 {
            edges.push((edge_key(t[k], t[(k + 1) % 3]), i as u32));
        }
    }
    edges.sort_unstable();
    edges
}

/// Which of the triangle's three edges has this key, and whether the
/// triangle runs along it from the lower to the higher vertex index.
fn edge_slot(t: &[u32; 3], key: u64) -> Option<(usize, bool)> {
    (0..3).find_map(|k| {
        let (a, b) = (t[k], t[(k + 1) % 3]);
        (edge_key(a, b) == key).then_some((k, a < b))
    })
}

/// Bounding-box size in millimetres computed in floating point, for the
/// error message when the integer conversion itself is out of range.
fn float_size_mm(raw: &RawMesh, mm_per_unit: f64) -> [f64; 3] {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for t in &raw.triangles {
        for &i in t {
            if let Some(p) = raw.positions.get(i as usize) {
                for a in 0..3 {
                    lo[a] = lo[a].min(p[a] * mm_per_unit);
                    hi[a] = hi[a].max(p[a] * mm_per_unit);
                }
            }
        }
    }
    [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]
}

/// Split the open edges into boundary loops. `None` if they do not form
/// simple loops (some vertex has other than two open edges).
fn trace_loops(open: &[u64]) -> Option<Vec<Vec<u32>>> {
    let mut ends: Vec<(u32, u32)> = Vec::with_capacity(open.len() * 2);
    for &k in open {
        let (a, b) = ((k >> 32) as u32, k as u32);
        ends.push((a, b));
        ends.push((b, a));
    }
    ends.sort_unstable();
    // Boundary vertex i is ends[2i].0, with neighbours ends[2i].1 and
    // ends[2i+1].1: every boundary vertex must have exactly two open edges.
    let count = ends.len() / 2;
    let mut bv: Vec<u32> = Vec::with_capacity(count);
    for i in 0..count {
        let v = ends[2 * i].0;
        if ends[2 * i + 1].0 != v || bv.last() == Some(&v) {
            return None;
        }
        bv.push(v);
    }
    let mut visited = vec![false; count];
    let mut loops = Vec::new();
    for i in 0..count {
        if visited[i] {
            continue;
        }
        let start = bv[i];
        let mut lp = vec![start];
        visited[i] = true;
        let mut prev = start;
        let mut cur = ends[2 * i].1;
        while cur != start {
            let s = bv.binary_search(&cur).ok()?;
            if visited[s] {
                return None;
            }
            visited[s] = true;
            lp.push(cur);
            let (n0, n1) = (ends[2 * s].1, ends[2 * s + 1].1);
            let next = if n0 == prev { n1 } else { n0 };
            prev = cur;
            cur = next;
        }
        if lp.len() < 3 {
            return None;
        }
        loops.push(lp);
    }
    Some(loops)
}

fn orient2(a: [i64; 2], b: [i64; 2], c: [i64; 2]) -> i128 {
    (b[0] - a[0]) as i128 * (c[1] - a[1]) as i128 - (b[1] - a[1]) as i128 * (c[0] - a[0]) as i128
}

/// Ear clipping of a counter-clockwise polygon. Returns triangles as index
/// triples into `pts`, or `None` if no valid ear can be found (the polygon
/// is degenerate or self-intersecting) or the work budget runs out.
fn ear_clip(pts: &[[i64; 2]], budget: &mut u64) -> Option<Vec<[usize; 3]>> {
    let n = pts.len();
    if n < 3 {
        return None;
    }
    let mut idx: Vec<usize> = (0..n).collect();
    let mut out = Vec::with_capacity(n - 2);
    while idx.len() > 3 {
        let m = idx.len();
        let mut found = None;
        'candidates: for i in 0..m {
            let (ia, ib, ic) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            let (a, b, c) = (pts[ia], pts[ib], pts[ic]);
            if orient2(a, b, c) <= 0 {
                continue;
            }
            for &j in &idx {
                if j == ia || j == ib || j == ic {
                    continue;
                }
                *budget = budget.checked_sub(1)?;
                let p = pts[j];
                if orient2(a, b, p) >= 0 && orient2(b, c, p) >= 0 && orient2(c, a, p) >= 0 {
                    continue 'candidates; // another vertex is in or on this ear
                }
            }
            found = Some(i);
            break;
        }
        let i = found?;
        let m = idx.len();
        out.push([idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]]);
        idx.remove(i);
    }
    if orient2(pts[idx[0]], pts[idx[1]], pts[idx[2]]) <= 0 {
        return None;
    }
    out.push([idx[0], idx[1], idx[2]]);
    Some(out)
}

/// Ear-clip a 3D loop on the coordinate plane closest to its best-fit plane.
/// Returns triangles as triples of positions within the loop.
fn ear_clip_loop(lp: &[u32], verts: &[P3], budget: &mut u64) -> Option<Vec<[usize; 3]>> {
    let n = lp.len();
    // Newell's method: the normal of the best-fit plane, exactly.
    let mut normal = [0i128; 3];
    for i in 0..n {
        let p = verts[lp[i] as usize];
        let q = verts[lp[(i + 1) % n] as usize];
        normal[0] += (p[1] - q[1]) as i128 * (p[2] + q[2]) as i128;
        normal[1] += (p[2] - q[2]) as i128 * (p[0] + q[0]) as i128;
        normal[2] += (p[0] - q[0]) as i128 * (p[1] + q[1]) as i128;
    }
    let axis = (0..3).max_by_key(|&a| (normal[a].unsigned_abs(), std::cmp::Reverse(a)))?;
    if normal[axis] == 0 {
        return None;
    }
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    // Walk the loop so that the projected polygon is counter-clockwise.
    let order: Vec<usize> =
        if normal[axis] > 0 { (0..n).collect() } else { (0..n).rev().collect() };
    let pts: Vec<[i64; 2]> = order
        .iter()
        .map(|&i| {
            let p = verts[lp[i] as usize];
            [p[u], p[v]]
        })
        .collect();
    let tris = ear_clip(&pts, budget)?;
    Some(tris.into_iter().map(|t| [order[t[0]], order[t[1]], order[t[2]]]).collect())
}

/// Triangulate one boundary loop without adding vertices. The result never
/// contains a zero-area triangle, a triangle that already exists, or an
/// interior edge that already exists in the mesh (which would make that edge
/// non-manifold). `None` if no such triangulation was found.
fn fill_loop(
    lp: &[u32],
    verts: &[P3],
    edge_exists: &dyn Fn(u64) -> bool,
    tri_exists: &dyn Fn([u32; 3]) -> bool,
    ear_budget: &mut u64,
) -> Option<Vec<[u32; 3]>> {
    let n = lp.len();
    if n < 3 {
        return None;
    }
    let ids = |t: &[usize; 3]| [lp[t[0]], lp[t[1]], lp[t[2]]];
    let valid = |cand: &[[usize; 3]]| {
        cand.iter().all(|t| {
            let tri = ids(t);
            if zero_area(verts, tri) || tri_exists(sorted3(tri)) {
                return false;
            }
            (0..3).all(|k| {
                let (p, q) = (t[k], t[(k + 1) % 3]);
                let gap = p.abs_diff(q);
                let on_loop = gap == 1 || gap == n - 1;
                on_loop || !edge_exists(edge_key(lp[p], lp[q]))
            })
        })
    };
    if let Some(cand) = ear_clip_loop(lp, verts, ear_budget) {
        if valid(&cand) {
            return Some(cand.iter().map(ids).collect());
        }
    }
    for apex in 0..n.min(FAN_ATTEMPTS) {
        let cand: Vec<[usize; 3]> =
            (1..n - 1).map(|i| [apex, (apex + i) % n, (apex + i + 1) % n]).collect();
        if valid(&cand) {
            return Some(cand.iter().map(ids).collect());
        }
    }
    None
}

/// Turn a raw mesh into a closed, outward-wound lattice mesh.
///
/// `mm_per_unit` converts the raw positions to millimetres. Returns the mesh
/// and a report of every repair, or an error explaining why the mesh cannot
/// be used.
pub fn import_raw(
    raw: &RawMesh,
    mm_per_unit: f64,
    opts: &ImportOptions,
) -> Result<(Mesh, ImportReport), ImportError> {
    let mut report = ImportReport { source_triangles: raw.triangles.len(), ..Default::default() };
    if !(mm_per_unit.is_finite() && mm_per_unit > 0.0) {
        return Err(ImportError::BadScale);
    }
    if raw.triangles.is_empty() {
        return Err(ImportError::EmptyMesh);
    }
    if raw.triangles.len() > MAX_TRIANGLES {
        return Err(ImportError::unsupported(format!(
            "the mesh has {} triangles, more than this importer can index. Export the part with \
             a coarser mesh.",
            raw.triangles.len()
        )));
    }
    let np = raw.positions.len();
    for t in &raw.triangles {
        if let Some(&i) = t.iter().find(|&&i| i as usize >= np) {
            return Err(ImportError::IndexOutOfRange { index: i as u64, vertices: np });
        }
    }
    if raw.positions.iter().flatten().any(|v| !v.is_finite()) {
        return Err(ImportError::NonFinite);
    }
    let limit_mm = MAX_EXTENT_NM as f64 / 1e6;

    // ---- 1 + 2: snap to the lattice and merge coincident vertices.
    let mut verts: Vec<P3> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(raw.triangles.len());
    {
        let mut remap = vec![NONE; np];
        let mut lattice: HashMap<P3, u32> = HashMap::new();
        let mut referenced = 0usize;
        for t in &raw.triangles {
            let mut out = [0u32; 3];
            for k in 0..3 {
                let r = t[k] as usize;
                if remap[r] == NONE {
                    referenced += 1;
                    let mut q = [0i64; 3];
                    for a in 0..3 {
                        let nm = (raw.positions[r][a] * mm_per_unit * 1e6).round();
                        // NaN and infinity (from overflow) are refused too.
                        if !nm.is_finite() || nm.abs() > COORD_LIMIT_NM {
                            return Err(ImportError::TooBig {
                                size_mm: float_size_mm(raw, mm_per_unit),
                                limit_mm,
                            });
                        }
                        q[a] = nm as i64;
                    }
                    let next = verts.len() as u32;
                    let id = *lattice.entry(q).or_insert(next);
                    if id == next {
                        verts.push(q);
                    }
                    remap[r] = id;
                }
                out[k] = remap[r];
            }
            tris.push(out);
        }
        report.merged_vertices = referenced - verts.len();
    }

    let mut lo = [i64::MAX; 3];
    let mut hi = [i64::MIN; 3];
    for p in &verts {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    let extent = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    if extent.iter().any(|&e| e > MAX_EXTENT_NM) {
        return Err(ImportError::TooBig {
            size_mm: [extent[0] as f64 / 1e6, extent[1] as f64 / 1e6, extent[2] as f64 / 1e6],
            limit_mm,
        });
    }
    if extent.iter().all(|&e| e == 0) {
        return Err(ImportError::ZeroSize);
    }
    for p in verts.iter_mut() {
        for a in 0..3 {
            p[a] -= lo[a];
        }
    }

    // ---- 3: degenerate triangles.
    let before = tris.len();
    tris.retain(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2] && !zero_area(&verts, *t));
    report.removed_degenerate = before - tris.len();

    // ---- 4: duplicate triangles (any rotation, either winding).
    let before = tris.len();
    let mut seen: HashSet<[u32; 3]> = HashSet::with_capacity(tris.len());
    tris.retain(|t| seen.insert(sorted3(*t)));
    report.removed_duplicates = before - tris.len();
    if tris.is_empty() {
        return Err(ImportError::ZeroVolume);
    }

    // ---- 5: edges, holes.
    let original = tris.len();
    let mut edges = build_edges(&tris);
    let mut open: Vec<u64> = Vec::new();
    let mut non_manifold = 0usize;
    let mut i = 0;
    while i < edges.len() {
        let mut j = i + 1;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            j += 1;
        }
        match j - i {
            1 => open.push(edges[i].0),
            2 => {}
            _ => non_manifold += 1,
        }
        i = j;
    }
    if non_manifold > 0 {
        return Err(ImportError::NonManifold { edges: non_manifold });
    }
    if !open.is_empty() {
        let loops =
            trace_loops(&open).ok_or(ImportError::BadBoundary { open_edges: open.len() })?;
        let largest = loops.iter().map(Vec::len).max().unwrap_or(0);
        if largest > opts.max_hole_edges {
            return Err(ImportError::OpenMesh {
                open_edges: open.len(),
                holes: loops.len(),
                largest_hole_edges: largest,
                max_hole_edges: opts.max_hole_edges,
            });
        }
        let mut added: Vec<[u32; 3]> = Vec::new();
        {
            let edge_exists = |k: u64| edges.binary_search_by_key(&k, |e| e.0).is_ok();
            let tri_exists = |t: [u32; 3]| seen.contains(&t);
            let mut ear_budget = EAR_BUDGET;
            for lp in &loops {
                let fill = fill_loop(lp, &verts, &edge_exists, &tri_exists, &mut ear_budget)
                    .ok_or(ImportError::HoleFillFailed { holes: loops.len() })?;
                added.extend(fill);
            }
        }
        report.filled_holes = loops.len();
        report.hole_triangles_added = added.len();
        tris.extend(added);
        edges = build_edges(&tris);
    }
    drop(seen);
    // Every edge must now be shared by exactly two triangles.
    let (pairs, rest) = edges.as_chunks::<2>();
    let paired = rest.is_empty()
        && pairs.iter().all(|p| p[0].0 == p[1].0)
        && pairs.windows(2).all(|w| w[0][0].0 != w[1][0].0);
    if !paired {
        return Err(ImportError::HoleFillFailed { holes: report.filled_holes.max(1) });
    }

    // ---- 6: consistent, outward winding per shell.
    let n = tris.len();
    let mut adj = vec![[NONE; 3]; n];
    let mut same = vec![0u8; n]; // bit k: neighbour across edge k runs the same way
    for pair in pairs {
        let (key, t1, t2) = (pair[0].0, pair[0].1 as usize, pair[1].1 as usize);
        let (Some((k1, d1)), Some((k2, d2))) = (edge_slot(&tris[t1], key), edge_slot(&tris[t2], key))
        else {
            return Err(ImportError::Invalid { reason: "internal edge table is inconsistent".into() });
        };
        adj[t1][k1] = t2 as u32;
        adj[t2][k2] = t1 as u32;
        if d1 == d2 {
            same[t1] |= 1 << k1;
            same[t2] |= 1 << k2;
        }
    }
    drop(edges);
    let mut shell = vec![NONE; n];
    let mut flip = vec![false; n];
    let mut shells = 0usize;
    let mut stack: Vec<u32> = Vec::new();
    for seed in 0..n {
        if shell[seed] != NONE {
            continue;
        }
        shell[seed] = shells as u32;
        stack.push(seed as u32);
        while let Some(t) = stack.pop() {
            let t = t as usize;
            for (k, &nb) in adj[t].iter().enumerate() {
                let nb = nb as usize;
                let want = flip[t] ^ ((same[t] >> k) & 1 == 1);
                if shell[nb] == NONE {
                    shell[nb] = shells as u32;
                    flip[nb] = want;
                    stack.push(nb as u32);
                } else if flip[nb] != want {
                    return Err(ImportError::NotOrientable);
                }
            }
        }
        shells += 1;
    }
    drop(adj);
    drop(same);
    let mut volume6 = vec![0i128; shells];
    for t in 0..n {
        let d = det6(&verts, tris[t]);
        volume6[shell[t] as usize] += if flip[t] { -d } else { d };
    }
    if volume6.contains(&0) {
        return Err(ImportError::ZeroVolume);
    }
    // Per shell: original triangles, and how many of them end up flipped.
    let mut shell_original = vec![0usize; shells];
    let mut shell_flipped = vec![0usize; shells];
    for t in 0..n {
        let s = shell[t] as usize;
        if volume6[s] < 0 {
            flip[t] = !flip[t];
        }
        if flip[t] {
            tris[t].swap(1, 2);
        }
        if t < original {
            shell_original[s] += 1;
            shell_flipped[s] += flip[t] as usize;
        }
    }
    // A shell was inward-wound in the file if most of its triangles had to be
    // turned over to face outward.
    let inward: Vec<bool> =
        (0..shells).map(|s| shell_flipped[s] * 2 > shell_original[s]).collect();

    // ---- 7: shells entirely inside another shell.
    let mut removed = vec![false; shells];
    if shells >= 2 {
        let mut members: Vec<Vec<u32>> = vec![Vec::new(); shells];
        let mut blo = vec![[i64::MAX; 3]; shells];
        let mut bhi = vec![[i64::MIN; 3]; shells];
        for t in 0..n {
            let s = shell[t] as usize;
            members[s].push(t as u32);
            for &v in &tris[t] {
                let p = verts[v as usize];
                for a in 0..3 {
                    blo[s][a] = blo[s][a].min(p[a]);
                    bhi[s][a] = bhi[s][a].max(p[a]);
                }
            }
        }
        // A shell strictly inside another has a strictly smaller bounding
        // box, so sweeping in order of minimum x only ever needs the shells
        // that started earlier and have not ended yet.
        let mut order: Vec<usize> = (0..shells).collect();
        order.sort_by_key(|&s| (blo[s][0], s));
        let mut active: Vec<usize> = Vec::new();
        let mut index: Vec<Option<SolidIndex>> = (0..shells).map(|_| None).collect();
        let mut stamp = vec![NONE; verts.len()];
        let mut generation = 0u32;
        for &a in &order {
            active.retain(|&b| bhi[b][0] > blo[a][0]);
            for &b in &active {
                let boxed = (0..3).all(|k| blo[b][k] < blo[a][k] && bhi[a][k] < bhi[b][k]);
                if !boxed {
                    continue;
                }
                let idx =
                    index[b].get_or_insert_with(|| SolidIndex::build(&verts, &tris, &members[b]));
                // `stamp` marks the vertices already tested for this pair.
                if generation == NONE - 1 {
                    stamp.fill(NONE);
                    generation = 0;
                }
                generation += 1;
                let inside = members[a].iter().all(|&t| {
                    tris[t as usize].iter().all(|&v| {
                        if stamp[v as usize] == generation {
                            return true;
                        }
                        stamp[v as usize] = generation;
                        idx.contains(&verts, &tris, verts[v as usize])
                    })
                });
                if inside {
                    removed[a] = true;
                    break;
                }
            }
            active.push(a);
        }
    }
    let removed_voids = (0..shells).filter(|&s| removed[s] && inward[s]).count();
    let removed_solids = (0..shells).filter(|&s| removed[s] && !inward[s]).count();
    report.removed_void_shells = removed_voids + removed_solids;
    report.shells = shells - report.removed_void_shells;
    // Triangles of a removed void were inward on purpose: turning them over
    // was not a winding repair, so they are not counted.
    report.flipped_triangles = (0..shells)
        .filter(|&s| !(removed[s] && inward[s]))
        .map(|s| shell_flipped[s])
        .sum();
    if report.removed_void_shells > 0 {
        report.notes.push(format!(
            "Removed {} enclosed shell(s): {} inward-wound void(s) and {} solid shell(s) inside \
             another shell. Enclosed voids are treated as solid.",
            report.removed_void_shells, removed_voids, removed_solids
        ));
    }

    // ---- 8: compact, re-anchor at the origin, final checks.
    let mut new_id = vec![NONE; verts.len()];
    let mut out_verts: Vec<P3> = Vec::new();
    let mut out_tris: Vec<[u32; 3]> = Vec::with_capacity(n);
    for t in 0..n {
        if removed[shell[t] as usize] {
            continue;
        }
        let mut o = [0u32; 3];
        for k in 0..3 {
            let v = tris[t][k] as usize;
            if new_id[v] == NONE {
                new_id[v] = out_verts.len() as u32;
                out_verts.push(verts[v]);
            }
            o[k] = new_id[v];
        }
        out_tris.push(o);
    }
    let mut lo = [i64::MAX; 3];
    for p in &out_verts {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
        }
    }
    let mut vertices: Vec<[i32; 3]> = Vec::with_capacity(out_verts.len());
    for p in &out_verts {
        let mut q = [0i32; 3];
        for a in 0..3 {
            q[a] = i32::try_from(p[a] - lo[a]).map_err(|_| ImportError::Invalid {
                reason: "a coordinate does not fit the lattice".into(),
            })?;
        }
        vertices.push(q);
    }
    let mesh = Mesh { vertices, triangles: out_tris };
    mesh.check_closed_oriented().map_err(|reason| ImportError::Invalid { reason })?;
    if mesh.signed_volume6() <= 0 {
        return Err(ImportError::ZeroVolume);
    }
    Ok((mesh, report))
}
