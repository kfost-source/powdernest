//! Mesh builder and mesh checks.

use pn_model::RawMesh;

/// An indexed triangle mesh under construction.
#[derive(Clone, Default)]
pub struct MB {
    pub p: Vec<[f64; 3]>,
    pub t: Vec<[u32; 3]>,
}

impl MB {
    pub fn new() -> MB {
        MB::default()
    }

    pub fn v(&mut self, p: [f64; 3]) -> u32 {
        self.p.push(p);
        (self.p.len() - 1) as u32
    }

    pub fn tri(&mut self, a: u32, b: u32, c: u32) {
        self.t.push([a, b, c]);
    }

    /// Quad a-b-c-d (in cyclic order) as two triangles sharing diagonal a-c.
    pub fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.t.push([a, b, c]);
        self.t.push([a, c, d]);
    }

    pub fn volume(&self) -> f64 {
        volume(&self.p, &self.t)
    }

    pub fn bbox(&self) -> Option<([f64; 3], [f64; 3])> {
        let mut it = self.p.iter();
        let f = *it.next()?;
        let (mut lo, mut hi) = (f, f);
        for q in it {
            for a in 0..3 {
                lo[a] = lo[a].min(q[a]);
                hi[a] = hi[a].max(q[a]);
            }
        }
        Some((lo, hi))
    }

    /// Move the bounding-box minimum to the origin, scale uniformly so the
    /// largest dimension is `size`, and make the winding outward.
    pub fn finish(mut self, size: f64) -> RawMesh {
        let ok = match self.bbox() {
            Some((lo, hi)) => {
                let m = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]);
                m.is_finite() && m > 0.0 && !self.t.is_empty()
            }
            None => false,
        };
        if !ok {
            // Unreachable for the shapes in this crate; a unit cube keeps the
            // promise that the result is always a valid solid.
            self = crate::prim::boxm([1.0, 1.0, 1.0]);
        }
        let (lo, hi) = self.bbox().unwrap_or(([0.0; 3], [1.0; 3]));
        let m = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]);
        let s = size / m;
        for q in self.p.iter_mut() {
            for a in 0..3 {
                q[a] = (q[a] - lo[a]) * s;
            }
        }
        if self.volume() < 0.0 {
            for t in self.t.iter_mut() {
                t.swap(1, 2);
            }
        }
        RawMesh {
            positions: self.p,
            triangles: self.t,
        }
    }
}

/// Signed volume (positive for outward winding). Triangles that refer to
/// missing vertices are ignored.
pub fn volume(p: &[[f64; 3]], t: &[[u32; 3]]) -> f64 {
    let mut s = 0.0f64;
    for tr in t {
        let (a, b, c) = match (
            p.get(tr[0] as usize),
            p.get(tr[1] as usize),
            p.get(tr[2] as usize),
        ) {
            (Some(a), Some(b), Some(c)) => (a, b, c),
            _ => continue,
        };
        let cx = b[1] * c[2] - b[2] * c[1];
        let cy = b[2] * c[0] - b[0] * c[2];
        let cz = b[0] * c[1] - b[1] * c[0];
        s += a[0] * cx + a[1] * cy + a[2] * cz;
    }
    s / 6.0
}

/// Twice the area of a triangle.
fn area2(a: &[f64; 3], b: &[f64; 3], c: &[f64; 3]) -> f64 {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let w = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = [
        u[1] * w[2] - u[2] * w[1],
        u[2] * w[0] - u[0] * w[2],
        u[0] * w[1] - u[1] * w[0],
    ];
    (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
}

/// Smallest triangle area that is not reported as degenerate, in mm^2.
const MIN_AREA_MM2: f64 = 1e-12;
/// Smallest allowed distance between two distinct vertices, in mm.
const MIN_DIST_MM: f64 = 1e-6;

pub fn check(raw: &RawMesh) -> Result<(), String> {
    let p = &raw.positions;
    let t = &raw.triangles;
    if t.is_empty() {
        return Err("mesh has no triangles".into());
    }
    if p.len() > u32::MAX as usize {
        return Err("mesh has too many vertices".into());
    }
    for (i, q) in p.iter().enumerate() {
        if !(q[0].is_finite() && q[1].is_finite() && q[2].is_finite()) {
            return Err(format!("vertex {i} is not finite"));
        }
    }
    let nv = p.len() as u64;
    let mut edges: Vec<u64> = Vec::with_capacity(t.len() * 3);
    for (i, tr) in t.iter().enumerate() {
        if tr.iter().any(|&v| v as u64 >= nv) {
            return Err(format!(
                "triangle {i} refers to a vertex that does not exist"
            ));
        }
        if tr[0] == tr[1] || tr[1] == tr[2] || tr[2] == tr[0] {
            return Err(format!("triangle {i} is degenerate (repeated vertex)"));
        }
        let a2 = area2(&p[tr[0] as usize], &p[tr[1] as usize], &p[tr[2] as usize]);
        if a2.is_nan() || a2 * 0.5 < MIN_AREA_MM2 {
            return Err(format!(
                "triangle {i} is degenerate (area {:.3e} mm^2)",
                a2 * 0.5
            ));
        }
        for k in 0..3 {
            edges.push(((tr[k] as u64) << 32) | tr[(k + 1) % 3] as u64);
        }
    }
    edges.sort_unstable();
    if edges.windows(2).any(|w| w[0] == w[1]) {
        return Err("an edge is used twice in the same direction (inconsistent winding or non-manifold edge)".into());
    }
    let mut open = 0usize;
    for &e in &edges {
        let rev = ((e & 0xffff_ffff) << 32) | (e >> 32);
        if edges.binary_search(&rev).is_err() {
            open += 1;
        }
    }
    if open > 0 {
        return Err(format!("mesh is not watertight: {open} open edge(s)"));
    }
    // Near-duplicate positions: sweep along a direction that is not aligned
    // with anything the generator (or a CAD system) produces, so few vertices
    // share a sweep coordinate.
    const D: [f64; 3] = [0.531_870_1, 0.317_934_7, 0.784_885_6];
    let mut order: Vec<(f64, u32)> = p
        .iter()
        .enumerate()
        .map(|(i, q)| (q[0] * D[0] + q[1] * D[1] + q[2] * D[2], i as u32))
        .collect();
    order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for i in 0..order.len() {
        let a = &p[order[i].1 as usize];
        let mut j = i + 1;
        while j < order.len() && order[j].0 - order[i].0 < MIN_DIST_MM {
            let b = &p[order[j].1 as usize];
            let d2 = (a[0] - b[0]) * (a[0] - b[0])
                + (a[1] - b[1]) * (a[1] - b[1])
                + (a[2] - b[2]) * (a[2] - b[2]);
            if d2 < MIN_DIST_MM * MIN_DIST_MM {
                return Err(format!(
                    "vertices {} and {} are closer than 1e-6 mm",
                    order[i].1.min(order[j].1),
                    order[i].1.max(order[j].1)
                ));
            }
            j += 1;
        }
    }
    Ok(())
}

fn find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        let g = parent[parent[x as usize] as usize];
        parent[x as usize] = g;
        x = g;
    }
    x
}

/// Keep the connected component with the largest positive volume (this also
/// drops enclosed void shells, whose volume is negative) and remove unused
/// vertices. `None` if no component encloses positive volume.
pub fn largest_component(m: MB) -> Option<MB> {
    if m.t.is_empty() {
        return None;
    }
    let n = m.p.len();
    let mut parent: Vec<u32> = (0..n as u32).collect();
    for t in &m.t {
        for &other in &t[1..] {
            let a = find(&mut parent, t[0]);
            let b = find(&mut parent, other);
            if a != b {
                // Deterministic union: the smaller root wins.
                let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                parent[hi as usize] = lo;
            }
        }
    }
    let mut vol = vec![0.0f64; n];
    let mut multi = false;
    let first = find(&mut parent, m.t[0][0]);
    for t in &m.t {
        let r = find(&mut parent, t[0]);
        if r != first {
            multi = true;
        }
        let (a, b, c) = (m.p[t[0] as usize], m.p[t[1] as usize], m.p[t[2] as usize]);
        let cx = b[1] * c[2] - b[2] * c[1];
        let cy = b[2] * c[0] - b[0] * c[2];
        let cz = b[0] * c[1] - b[1] * c[0];
        vol[r as usize] += a[0] * cx + a[1] * cy + a[2] * cz;
    }
    if !multi {
        return if vol[first as usize] > 0.0 {
            Some(m)
        } else {
            None
        };
    }
    let mut best: Option<u32> = None;
    for r in 0..n as u32 {
        if vol[r as usize] > 0.0 && best.is_none_or(|b| vol[r as usize] > vol[b as usize]) {
            best = Some(r);
        }
    }
    let best = best?;
    let mut remap = vec![u32::MAX; n];
    let mut out = MB::new();
    for t in &m.t {
        if find(&mut parent, t[0]) != best {
            continue;
        }
        let mut nt = [0u32; 3];
        for k in 0..3 {
            let i = t[k] as usize;
            if remap[i] == u32::MAX {
                remap[i] = out.v(m.p[i]);
            }
            nt[k] = remap[i];
        }
        out.t.push(nt);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube_at(m: &mut MB, o: [f64; 3], s: f64, inward: bool, order: [usize; 3]) {
        let b = m.p.len() as u32;
        for c in 0..8 {
            m.v([
                o[0] + s * (c & 1) as f64,
                o[1] + s * (c >> 1 & 1) as f64,
                o[2] + s * (c >> 2 & 1) as f64,
            ]);
        }
        // corners: bit 0 = x, bit 1 = y, bit 2 = z
        #[rustfmt::skip]
        let faces = [
            [0, 2, 3], [0, 3, 1], [4, 5, 7], [4, 7, 6], [0, 1, 5], [0, 5, 4],
            [2, 6, 7], [2, 7, 3], [0, 4, 6], [0, 6, 2], [1, 3, 7], [1, 7, 5],
        ];
        for t in faces {
            // The same triangle, starting from a different corner.
            let t = [t[order[0]], t[order[1]], t[order[2]]];
            if inward {
                m.tri(b + t[0], b + t[2], b + t[1]);
            } else {
                m.tri(b + t[0], b + t[1], b + t[2]);
            }
        }
    }

    #[test]
    fn checks_and_components() {
        for order in [[0, 1, 2], [1, 2, 0], [2, 0, 1]] {
            let mut m = MB::new();
            cube_at(&mut m, [0.0; 3], 1.0, false, order); // small solid
            cube_at(&mut m, [5.0; 3], 3.0, false, order); // large solid
            cube_at(&mut m, [6.0; 3], 1.0, true, order); // void inside the large one
            assert!((m.volume() - (1.0 + 27.0 - 1.0)).abs() < 1e-9);
            let raw = RawMesh {
                positions: m.p.clone(),
                triangles: m.t.clone(),
            };
            check(&raw).unwrap();
            let big = largest_component(m).unwrap();
            assert_eq!((big.p.len(), big.t.len()), (8, 12));
            assert!((big.volume() - 27.0).abs() < 1e-9);
            let raw = big.finish(6.0);
            check(&raw).unwrap();
            assert!((volume(&raw.positions, &raw.triangles) - 216.0).abs() < 1e-9);
        }
        // Only a void: nothing to keep.
        let mut m = MB::new();
        cube_at(&mut m, [0.0; 3], 1.0, true, [0, 1, 2]);
        assert!(largest_component(m).is_none());
    }

    #[test]
    fn check_reports_defects() {
        let mut m = MB::new();
        cube_at(&mut m, [0.0; 3], 1.0, false, [0, 1, 2]);
        let good = RawMesh {
            positions: m.p.clone(),
            triangles: m.t.clone(),
        };
        check(&good).unwrap();

        let mut open = good.clone();
        open.triangles.pop();
        assert!(check(&open).unwrap_err().contains("watertight"));

        let mut flipped = good.clone();
        flipped.triangles[0].swap(1, 2);
        assert!(check(&flipped).is_err());

        let mut close = good.clone();
        close.positions[1] = [1e-7, 0.0, 0.0];
        assert!(check(&close).is_err());

        let mut dup = good.clone();
        dup.positions.push([1.0, 1.0, 1.0 + 5e-7]);
        assert!(check(&dup).unwrap_err().contains("closer"));

        let mut nan = good.clone();
        nan.positions[3][1] = f64::NAN;
        assert!(check(&nan).is_err());

        // A sliver: three collinear points.
        let mut sliver = good.clone();
        let b = sliver.positions.len() as u32;
        sliver
            .positions
            .extend([[3.0, 0.0, 0.0], [4.0, 0.0, 0.0], [5.0, 0.0, 0.0]]);
        sliver.triangles.push([b, b + 1, b + 2]);
        assert!(check(&sliver).unwrap_err().contains("degenerate"));
    }
}
