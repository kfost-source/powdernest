//! Exact point-in-solid test on the integer lattice.
//!
//! A ray is cast from the query point in +X. A triangle is crossed if the
//! point's (y, z) lies inside the triangle's projection on the YZ plane under
//! a top-left fill rule, and the triangle's plane lies beyond the point. The
//! rule assigns every (y, z) on a shared projected edge or vertex to exactly
//! one side, so rays through edges and vertices are counted correctly
//! without perturbation. Crossings are summed with the sign of the normal's
//! x component; a non-zero total means inside. All arithmetic is i128.

pub(crate) type P3 = [i64; 3];

/// Upper limit on grid cells along one axis.
const MAX_CELLS_PER_AXIS: i64 = 4096;

/// One projected edge a -> b of a counter-clockwise triangle: is p inside?
fn edge_inside(a: (i64, i64), b: (i64, i64), p: (i64, i64)) -> bool {
    let dy = (b.0 - a.0) as i128;
    let dz = (b.1 - a.1) as i128;
    let e = dy * (p.1 - a.1) as i128 - dz * (p.0 - a.0) as i128;
    e > 0 || (e == 0 && (dz < 0 || (dz == 0 && dy > 0)))
}

/// Contribution (+1, -1 or 0) of triangle (a, b, c) to the +X ray from `p`.
pub(crate) fn ray_crossing(a: P3, b: P3, c: P3, p: P3) -> i32 {
    let u = [(b[0] - a[0]) as i128, (b[1] - a[1]) as i128, (b[2] - a[2]) as i128];
    let v = [(c[0] - a[0]) as i128, (c[1] - a[1]) as i128, (c[2] - a[2]) as i128];
    let nx = u[1] * v[2] - u[2] * v[1];
    if nx == 0 {
        return 0; // edge-on to the ray: its neighbours account for it
    }
    let (pa, mut pb, mut pc) = ((a[1], a[2]), (b[1], b[2]), (c[1], c[2]));
    if nx < 0 {
        std::mem::swap(&mut pb, &mut pc);
    }
    let q = (p[1], p[2]);
    if !(edge_inside(pa, pb, q) && edge_inside(pb, pc, q) && edge_inside(pc, pa, q)) {
        return 0;
    }
    let ny = u[2] * v[0] - u[0] * v[2];
    let nz = u[0] * v[1] - u[1] * v[0];
    // n . (p - a) = nx * (p.x - plane.x), so the plane is beyond the point
    // exactly when this has the opposite sign to nx.
    let d = nx * (p[0] - a[0]) as i128 + ny * (p[1] - a[1]) as i128 + nz * (p[2] - a[2]) as i128;
    if nx > 0 && d < 0 {
        1
    } else if nx < 0 && d > 0 {
        -1
    } else {
        0
    }
}

/// A uniform grid over the YZ projection of one shell, listing for each cell
/// the triangles whose projected bounding box touches it.
pub(crate) struct SolidIndex {
    lo: (i64, i64),
    hi: (i64, i64),
    cell: (i64, i64),
    ny: usize,
    nz: usize,
    start: Vec<usize>,
    items: Vec<u32>,
}

fn tri_points(verts: &[P3], t: &[u32; 3]) -> (P3, P3, P3) {
    (verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize])
}

impl SolidIndex {
    /// Index the triangles `ids` (indices into `tris`).
    pub(crate) fn build(verts: &[P3], tris: &[[u32; 3]], ids: &[u32]) -> SolidIndex {
        // Triangles that project to a line never count; leave them out.
        let mut keep: Vec<u32> = Vec::new();
        let mut lo = (i64::MAX, i64::MAX);
        let mut hi = (i64::MIN, i64::MIN);
        // Summed projected bounding-box sizes, to choose the cell size.
        let mut span = (0i128, 0i128);
        for &id in ids {
            let (a, b, c) = tri_points(verts, &tris[id as usize]);
            let nx = (b[1] - a[1]) as i128 * (c[2] - a[2]) as i128
                - (b[2] - a[2]) as i128 * (c[1] - a[1]) as i128;
            if nx == 0 {
                continue;
            }
            keep.push(id);
            let (y0, y1) = (a[1].min(b[1]).min(c[1]), a[1].max(b[1]).max(c[1]));
            let (z0, z1) = (a[2].min(b[2]).min(c[2]), a[2].max(b[2]).max(c[2]));
            lo = (lo.0.min(y0), lo.1.min(z0));
            hi = (hi.0.max(y1), hi.1.max(z1));
            span.0 += (y1 - y0) as i128;
            span.1 += (z1 - z0) as i128;
        }
        if keep.is_empty() {
            return SolidIndex {
                lo: (0, 0),
                hi: (-1, -1),
                cell: (1, 1),
                ny: 0,
                nz: 0,
                start: vec![0],
                items: Vec::new(),
            };
        }
        // Start with cells about the size of an average triangle on each
        // axis separately (long thin triangles then get long thin cells), and
        // coarsen until the table is no larger than a small multiple of the
        // triangle count.
        let count = keep.len() as i128;
        let range = (hi.0 - lo.0, hi.1 - lo.1);
        let mut cell = (
            ((span.0 / count) as i64).max(range.0 / MAX_CELLS_PER_AXIS + 1).max(1),
            ((span.1 / count) as i64).max(range.1 / MAX_CELLS_PER_AXIS + 1).max(1),
        );
        let budget = keep.len() as u64 * 8 + 1024;
        loop {
            let ny = (range.0 / cell.0 + 1) as usize;
            let nz = (range.1 / cell.1 + 1) as usize;
            let mut index =
                SolidIndex { lo, hi, cell, ny, nz, start: Vec::new(), items: Vec::new() };
            let mut entries: u64 = if (ny as u64) * (nz as u64) > budget { u64::MAX } else { 0 };
            if entries == 0 {
                for &id in &keep {
                    let (y0, y1, z0, z1) = index.cell_range(verts, &tris[id as usize]);
                    entries += ((y1 - y0 + 1) * (z1 - z0 + 1)) as u64;
                }
            }
            if entries > budget && (ny > 1 || nz > 1) {
                cell = (cell.0.saturating_mul(2), cell.1.saturating_mul(2));
                continue;
            }
            let mut start = vec![0usize; ny * nz + 1];
            for &id in &keep {
                let (y0, y1, z0, z1) = index.cell_range(verts, &tris[id as usize]);
                for y in y0..=y1 {
                    for z in z0..=z1 {
                        start[y * nz + z + 1] += 1;
                    }
                }
            }
            for i in 0..ny * nz {
                start[i + 1] += start[i];
            }
            let mut fill = start.clone();
            let mut items = vec![0u32; entries as usize];
            for &id in &keep {
                let (y0, y1, z0, z1) = index.cell_range(verts, &tris[id as usize]);
                for y in y0..=y1 {
                    for z in z0..=z1 {
                        let slot = &mut fill[y * nz + z];
                        items[*slot] = id;
                        *slot += 1;
                    }
                }
            }
            index.start = start;
            index.items = items;
            return index;
        }
    }

    fn cell_of(&self, y: i64, z: i64) -> (usize, usize) {
        let cy = (((y - self.lo.0) / self.cell.0).max(0) as usize).min(self.ny - 1);
        let cz = (((z - self.lo.1) / self.cell.1).max(0) as usize).min(self.nz - 1);
        (cy, cz)
    }

    fn cell_range(&self, verts: &[P3], t: &[u32; 3]) -> (usize, usize, usize, usize) {
        let (a, b, c) = tri_points(verts, t);
        let (y0, z0) = self.cell_of(a[1].min(b[1]).min(c[1]), a[2].min(b[2]).min(c[2]));
        let (y1, z1) = self.cell_of(a[1].max(b[1]).max(c[1]), a[2].max(b[2]).max(c[2]));
        (y0, y1, z0, z1)
    }

    /// True if `p` is inside the solid bounded by the indexed triangles
    /// (which must form closed, consistently wound shells). Points exactly
    /// on the surface may go either way.
    pub(crate) fn contains(&self, verts: &[P3], tris: &[[u32; 3]], p: P3) -> bool {
        if self.ny == 0
            || p[1] < self.lo.0
            || p[1] > self.hi.0
            || p[2] < self.lo.1
            || p[2] > self.hi.1
        {
            return false;
        }
        let (cy, cz) = self.cell_of(p[1], p[2]);
        let cell = cy * self.nz + cz;
        let mut winding = 0i32;
        for &id in &self.items[self.start[cell]..self.start[cell + 1]] {
            let (a, b, c) = tri_points(verts, &tris[id as usize]);
            winding += ray_crossing(a, b, c, p);
        }
        winding != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(s: i64) -> (Vec<P3>, Vec<[u32; 3]>) {
        let verts = vec![
            [0, 0, 0], [s, 0, 0], [s, s, 0], [0, s, 0],
            [0, 0, s], [s, 0, s], [s, s, s], [0, s, s],
        ];
        let tris = vec![
            [0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7],
            [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5],
            [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7],
        ];
        (verts, tris)
    }

    #[test]
    fn cube_inside_outside_and_rays_through_edges() {
        let (v, t) = cube(10);
        let ids: Vec<u32> = (0..t.len() as u32).collect();
        let idx = SolidIndex::build(&v, &t, &ids);
        // Every interior lattice point is inside, including those whose ray
        // leaves through the diagonal edge or a corner of the +X face.
        for x in 1..10 {
            for y in 1..10 {
                for z in 1..10 {
                    assert!(idx.contains(&v, &t, [x, y, z]), "{x} {y} {z}");
                }
            }
        }
        // Points outside, including ones whose ray grazes edges, corners and
        // faces of the cube.
        for x in [-5i64, 11, 15] {
            for y in -2..=12 {
                for z in -2..=12 {
                    assert!(!idx.contains(&v, &t, [x, y, z]), "{x} {y} {z}");
                }
            }
        }
        for y in [-1i64, 11] {
            for x in -2..=12 {
                for z in -2..=12 {
                    assert!(!idx.contains(&v, &t, [x, y, z]));
                    assert!(!idx.contains(&v, &t, [x, z, y]));
                }
            }
        }
    }

    #[test]
    fn octahedron_rays_through_vertices() {
        // The ray from the centre leaves exactly through the +X apex, where
        // four triangles meet.
        let v: Vec<P3> = vec![[9, 0, 0], [-9, 0, 0], [0, 9, 0], [0, -9, 0], [0, 0, 9], [0, 0, -9]];
        let t: Vec<[u32; 3]> = vec![
            [0, 2, 4], [2, 1, 4], [1, 3, 4], [3, 0, 4],
            [2, 0, 5], [1, 2, 5], [3, 1, 5], [0, 3, 5],
        ];
        let ids: Vec<u32> = (0..8).collect();
        let idx = SolidIndex::build(&v, &t, &ids);
        assert!(idx.contains(&v, &t, [0, 0, 0]));
        assert!(idx.contains(&v, &t, [-8, 0, 0]));
        assert!(idx.contains(&v, &t, [1, 1, 1]));
        assert!(!idx.contains(&v, &t, [-10, 0, 0]));
        assert!(!idx.contains(&v, &t, [10, 0, 0]));
        assert!(!idx.contains(&v, &t, [4, 4, 4]));
        assert!(!idx.contains(&v, &t, [-20, 9, 0]));
        assert!(!idx.contains(&v, &t, [-20, 0, 9]));
    }
}
