//! The packer's exact scanline voxelizer.
//!
//! Same definition as everywhere else (decision 5): cell (i,j,k) of size `c`
//! is an open cube; it is occupied if a triangle intersects it or its centre
//! is inside the solid. The method differs from the verifier's on purpose.
//! Here every triangle is rasterised row by row: for a row of cells (fixed
//! j, k) the cells a triangle touches form one interval of i, obtained in
//! closed form from the plane and edge inequalities. Interior cells come
//! from a ray cast along +X, filled as runs. All arithmetic is exact
//! (i128); the test suite checks bit-for-bit agreement with the verifier.

use crate::bits::Bits3;
use pn_model::Mesh;

/// Which triangle-touched cells `voxelize_ex` should also report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    None,
    /// Cells whose closed box is touched by any triangle.
    All,
    /// Cells whose closed box is touched by a triangle whose normal points
    /// downward (n.z < 0). Closed cells matter: a face lying exactly on a
    /// cell boundary touches no open cell at all.
    Down,
}

pub struct Solid {
    pub v: Vec<[i64; 3]>,
    pub t: Vec<[u32; 3]>,
    /// Bounding-box extent in nm (the minimum corner is the origin).
    pub ext: [i64; 3],
    /// Triangles binned on a YZ grid for region queries.
    bin: i64,
    nb: [i64; 2],
    bins: Vec<Vec<u32>>,
}

fn fdiv(a: i128, b: i128) -> i128 {
    a.div_euclid(b)
}

impl Solid {
    pub fn new(mesh: &Mesh, rotation: u16) -> Solid {
        let m = pn_model::rotate_canonical(mesh, rotation);
        let v: Vec<[i64; 3]> = m.vertices.iter().map(|p| [p[0] as i64, p[1] as i64, p[2] as i64]).collect();
        let e = m.extent();
        let bin = (e[1].max(e[2]) / 48).max(1);
        let nb = [e[1] / bin + 1, e[2] / bin + 1];
        let mut bins: Vec<Vec<u32>> = vec![Vec::new(); (nb[0] * nb[1]) as usize];
        for (ti, t) in m.triangles.iter().enumerate() {
            let p = [v[t[0] as usize], v[t[1] as usize], v[t[2] as usize]];
            let y0 = p[0][1].min(p[1][1]).min(p[2][1]) / bin;
            let y1 = p[0][1].max(p[1][1]).max(p[2][1]) / bin;
            let z0 = p[0][2].min(p[1][2]).min(p[2][2]) / bin;
            let z1 = p[0][2].max(p[1][2]).max(p[2][2]) / bin;
            for bz in z0..=z1 {
                for by in y0..=y1 {
                    bins[(bz * nb[0] + by) as usize].push(ti as u32);
                }
            }
        }
        Solid { v, t: m.triangles, ext: e, bin, nb, bins }
    }

    /// Cells of size `cell` spanned along each axis.
    pub fn dims(&self, cell: i64) -> [i64; 3] {
        [
            ((self.ext[0] + cell - 1) / cell).max(1),
            ((self.ext[1] + cell - 1) / cell).max(1),
            ((self.ext[2] + cell - 1) / cell).max(1),
        ]
    }

    /// Triangles whose YZ bounding box may overlap `[y0,y1] × [z0,z1]` (nm).
    fn candidates(&self, y0: i64, y1: i64, z0: i64, z1: i64, stamp: &mut Vec<bool>, out: &mut Vec<u32>) {
        out.clear();
        let by0 = (y0.max(0) / self.bin).min(self.nb[0] - 1);
        let by1 = (y1.max(0) / self.bin).min(self.nb[0] - 1);
        let bz0 = (z0.max(0) / self.bin).min(self.nb[1] - 1);
        let bz1 = (z1.max(0) / self.bin).min(self.nb[1] - 1);
        if y1 < 0 || z1 < 0 || y0 > self.ext[1] || z0 > self.ext[2] {
            return;
        }
        for bz in bz0..=bz1 {
            for by in by0..=by1 {
                for &ti in &self.bins[(bz * self.nb[0] + by) as usize] {
                    if !stamp[ti as usize] {
                        stamp[ti as usize] = true;
                        out.push(ti);
                    }
                }
            }
        }
        for &ti in out.iter() {
            stamp[ti as usize] = false;
        }
        out.sort_unstable();
    }

    /// Occupancy of the cell box `origin .. origin + dims` at cell size
    /// `cell` (nm), in the solid's own frame.
    pub fn voxelize(&self, cell: i64, origin: [i64; 3], dims: [usize; 3]) -> Bits3 {
        self.voxelize_ex(cell, origin, dims, Surface::None).0
    }

    /// As `voxelize`, and optionally also the cells that triangles pass
    /// through (all triangles, or only those facing downward).
    pub fn voxelize_ex(&self, cell: i64, origin: [i64; 3], dims: [usize; 3], surface: Surface) -> (Bits3, Option<Bits3>) {
        let mut out = Bits3::new(dims);
        let mut surf = match surface {
            Surface::None => None,
            _ => Some(Bits3::new(dims)),
        };
        if dims.iter().any(|d| *d == 0) {
            return (out, surf);
        }
        let c = cell as i128;
        let (ox, oy, oz) = (origin[0] as i128, origin[1] as i128, origin[2] as i128);
        let (nx, ny, nz) = (dims[0] as i128, dims[1] as i128, dims[2] as i128);
        let mut stamp = vec![false; self.t.len()];
        let mut cand = Vec::new();
        self.candidates(
            origin[1] * cell,
            (origin[1] + dims[1] as i64) * cell,
            origin[2] * cell,
            (origin[2] + dims[2] as i64) * cell,
            &mut stamp,
            &mut cand,
        );
        // (row, cells below the crossing within this region, orientation)
        let mut events: Vec<(u32, u32, i8)> = Vec::new();
        for &ti in &cand {
            let t = self.t[ti as usize];
            let p: [[i128; 3]; 3] = [
                [self.v[t[0] as usize][0] as i128, self.v[t[0] as usize][1] as i128, self.v[t[0] as usize][2] as i128],
                [self.v[t[1] as usize][0] as i128, self.v[t[1] as usize][1] as i128, self.v[t[1] as usize][2] as i128],
                [self.v[t[2] as usize][0] as i128, self.v[t[2] as usize][1] as i128, self.v[t[2] as usize][2] as i128],
            ];
            let e1 = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
            let e2 = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
            let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            if n == [0, 0, 0] {
                continue;
            }
            let lo = [p[0][0].min(p[1][0]).min(p[2][0]), p[0][1].min(p[1][1]).min(p[2][1]), p[0][2].min(p[1][2]).min(p[2][2])];
            let hi = [p[0][0].max(p[1][0]).max(p[2][0]), p[0][1].max(p[1][1]).max(p[2][1]), p[0][2].max(p[1][2]).max(p[2][2])];

            // ---- (a) cells the triangle passes through -------------------
            // Occupancy uses open cells (decision 5). The optional surface
            // output uses closed cells, so that a face lying exactly on a
            // cell boundary still marks the cells on both sides of it.
            let na = n[0] * p[0][0] + n[1] * p[0][1] + n[2] * p[0][2];
            let mut smin = 0i128;
            let mut smax = 0i128;
            for a in 0..3 {
                let v = n[a] * c;
                if v < 0 {
                    smin += v;
                } else {
                    smax += v;
                }
            }
            // Edge functions of the three projections. For projection
            // dropping axis k with (u,w) = (k+1,k+2): value at the most
            // favourable corner of cell (i,j,k) is
            //   ca·u0 + cb·w0 + cc   (cc includes max(0,ca)·c + max(0,cb)·c)
            let mut edges: [[(i128, i128, i128); 3]; 3] = [[(0, 0, 0); 3]; 3];
            for k in 0..3 {
                if n[k] == 0 {
                    continue;
                }
                let (u, w) = ((k + 1) % 3, (k + 2) % 3);
                let sg: i128 = if n[k] > 0 { 1 } else { -1 };
                for e in 0..3 {
                    let a = p[e];
                    let b = p[(e + 1) % 3];
                    let du = b[u] - a[u];
                    let dw = b[w] - a[w];
                    let ca = -sg * dw;
                    let cb = sg * du;
                    let cc = sg * (dw * a[u] - du * a[w]) + ca.max(0) * c + cb.max(0) * c;
                    edges[k][e] = (ca, cb, cc);
                }
            }
            let want_surf = match surface {
                Surface::None => false,
                Surface::All => true,
                Surface::Down => n[2] < 0,
            };
            for pass in 0..2 {
                let closed = pass == 1;
                if closed && !want_surf {
                    break;
                }
                // cells whose (open | closed) box meets [lo,hi] along each axis
                let rng = |a: usize, o: i128, n_: i128| -> (i128, i128) {
                    if closed {
                        ((-fdiv(-lo[a], c) - 1).max(o), fdiv(hi[a], c).min(o + n_ - 1))
                    } else {
                        (fdiv(lo[a], c).max(o), (-fdiv(-hi[a], c) - 1).min(o + n_ - 1))
                    }
                };
                let (i_min, i_max) = rng(0, ox, nx);
                let (j_min, j_max) = rng(1, oy, ny);
                let (k_min, k_max) = rng(2, oz, nz);
                if i_min > i_max || j_min > j_max || k_min > k_max {
                    continue;
                }
                // slope·i + rest > 0   (>= 0 for closed cells)
                let cut = |slope: i128, rest: i128, a: &mut i128, b: &mut i128| -> bool {
                    if slope == 0 {
                        if closed {
                            rest >= 0
                        } else {
                            rest > 0
                        }
                    } else if slope > 0 {
                        // i > -rest/slope   (i >= for closed)
                        *a = (*a).max(if closed { -fdiv(rest, slope) } else { fdiv(-rest, slope) + 1 });
                        true
                    } else {
                        // i < rest/(-slope)   (i <= for closed)
                        *b = (*b).min(if closed { fdiv(rest, -slope) } else { -fdiv(-rest, -slope) - 1 });
                        true
                    }
                };
                for k in k_min..=k_max {
                    'rows: for j in j_min..=j_max {
                        let (y0, z0) = (j * c, k * c);
                        // projection dropping X: (u,w) = (y,z), independent of i
                        if n[0] != 0 {
                            for e in 0..3 {
                                let (ca, cb, cc) = edges[0][e];
                                let v = ca * y0 + cb * z0 + cc;
                                if v < 0 || (!closed && v == 0) {
                                    continue 'rows;
                                }
                            }
                        }
                        let mut a = i_min;
                        let mut b = i_max;
                        // plane: min < 0 < max over the cell (<=, >= for closed)
                        let r = n[1] * y0 + n[2] * z0 - na;
                        let px = n[0] * c;
                        if !cut(px, r + smax, &mut a, &mut b) || !cut(-px, -(r + smin), &mut a, &mut b) {
                            continue;
                        }
                        // projection dropping Z: (u,w) = (x,y)
                        if n[2] != 0 {
                            for e in 0..3 {
                                let (ca, cb, cc) = edges[2][e];
                                if !cut(ca * c, cb * y0 + cc, &mut a, &mut b) {
                                    continue 'rows;
                                }
                            }
                        }
                        // projection dropping Y: (u,w) = (z,x)
                        if n[1] != 0 {
                            for e in 0..3 {
                                let (ca, cb, cc) = edges[1][e];
                                if !cut(cb * c, ca * z0 + cc, &mut a, &mut b) {
                                    continue 'rows;
                                }
                            }
                        }
                        if a <= b {
                            let (y, z, x0, x1) = ((j - oy) as usize, (k - oz) as usize, (a - ox) as usize, (b - ox + 1) as usize);
                            if closed {
                                if let Some(sf) = surf.as_mut() {
                                    sf.set_range(y, z, x0, x1);
                                }
                            } else {
                                out.set_range(y, z, x0, x1);
                            }
                        }
                    }
                }
            }

            // ---- (b) crossings of the +X rays through cell centres --------
            // Doubled coordinates make the centres integers: (2j+1)·c.
            if n[0] == 0 || 2 * hi[0] <= (2 * ox + 1) * c {
                continue;
            }
            let a2 = [2 * p[0][0], 2 * p[0][1], 2 * p[0][2]];
            let mut b2 = [2 * p[1][0], 2 * p[1][1], 2 * p[1][2]];
            let mut d2 = [2 * p[2][0], 2 * p[2][1], 2 * p[2][2]];
            let n2 = [4 * n[0], 4 * n[1], 4 * n[2]];
            let sign: i8 = if n[0] > 0 { 1 } else { -1 };
            if n[0] < 0 {
                std::mem::swap(&mut b2, &mut d2); // counter-clockwise in (y,z)
            }
            let (dn, sg) = if n2[0] > 0 { (n2[0], 1i128) } else { (-n2[0], -1i128) };
            let j0 = (fdiv(2 * lo[1], 2 * c) - 1).max(oy);
            let j1 = (fdiv(2 * hi[1], 2 * c) + 1).min(oy + ny - 1);
            let k0 = (fdiv(2 * lo[2], 2 * c) - 1).max(oz);
            let k1 = (fdiv(2 * hi[2], 2 * c) + 1).min(oz + nz - 1);
            let es = [(a2, b2), (b2, d2), (d2, a2)];
            for k in k0..=k1 {
                let cz = (2 * k + 1) * c;
                for j in j0..=j1 {
                    let cy = (2 * j + 1) * c;
                    let mut inside = true;
                    for (s, e) in &es {
                        let du = e[1] - s[1];
                        let dw = e[2] - s[2];
                        let f = du * (cz - s[2]) - dw * (cy - s[1]);
                        if !(f > 0 || (f == 0 && (dw < 0 || (dw == 0 && du > 0)))) {
                            inside = false;
                            break;
                        }
                    }
                    if !inside {
                        continue;
                    }
                    // x_hit·n.x = a.x·n.x − n.y(cy−a.y) − n.z(cz−a.z)
                    let num = sg * (a2[0] * n2[0] - n2[1] * (cy - a2[1]) - n2[2] * (cz - a2[2]));
                    // number of centres (2i+1)·c strictly below the crossing
                    let cnt = fdiv(num - c * dn + 2 * c * dn - 1, 2 * c * dn);
                    let local = (cnt - ox).clamp(0, nx);
                    if local > 0 {
                        let row = ((k - oz) * ny + (j - oy)) as u32;
                        events.push((row, local as u32, sign));
                    }
                }
            }
        }
        // Fill the runs where the winding number is non-zero.
        events.sort_unstable();
        let mut s = 0usize;
        while s < events.len() {
            let row = events[s].0;
            let mut e = s;
            let mut total = 0i32;
            while e < events.len() && events[e].0 == row {
                total += events[e].2 as i32;
                e += 1;
            }
            let (y, z) = ((row as usize) % dims[1], (row as usize) / dims[1]);
            let mut cur = total;
            let mut prev = 0usize;
            for ev in &events[s..e] {
                let pos = ev.1 as usize;
                if cur != 0 && pos > prev {
                    out.set_range(y, z, prev, pos);
                }
                cur -= ev.2 as i32;
                prev = pos;
            }
            s = e;
        }
        (out, surf)
    }

    /// The whole solid at cell size `cell`.
    pub fn voxelize_all(&self, cell: i64) -> Bits3 {
        let d = self.dims(cell);
        self.voxelize(cell, [0, 0, 0], [d[0] as usize, d[1] as usize, d[2] as usize])
    }
}

/// The 13 directions of a 26-sided discrete hull: axes, face diagonals and
/// body diagonals.
const DOP_DIRS: [[i64; 3]; 13] = [
    [1, 0, 0], [0, 1, 0], [0, 0, 1],
    [1, 1, 0], [1, -1, 0], [1, 0, 1], [1, 0, -1], [0, 1, 1], [0, 1, -1],
    [1, 1, 1], [1, 1, -1], [1, -1, 1], [1, -1, -1],
];

impl Solid {
    /// Support values of the solid along the 13 hull directions: (min, max)
    /// of `d · v` over the vertices.
    fn dop(&self) -> [(i64, i64); 13] {
        let mut s = [(i64::MAX, i64::MIN); 13];
        for v in &self.v {
            for (k, d) in DOP_DIRS.iter().enumerate() {
                let p = d[0] * v[0] + d[1] * v[1] + d[2] * v[2];
                s[k].0 = s[k].0.min(p);
                s[k].1 = s[k].1.max(p);
            }
        }
        s
    }

    /// Cells that meet the solid's 26-sided hull (a superset of its convex
    /// hull, which in turn contains the solid). Used when parts may not be
    /// nested inside each other's concavities. A cell passes when its open
    /// box meets every one of the 13 slabs, so the result is nested across
    /// cell sizes in the same way as the true voxelization.
    pub fn voxelize_hull(&self, cell: i64, origin: [i64; 3], dims: [usize; 3]) -> Bits3 {
        let mut out = Bits3::new(dims);
        let dop = self.dop();
        for z in 0..dims[2] {
            for y in 0..dims[1] {
                'cells: for x in 0..dims[0] {
                    let lo = [(origin[0] + x as i64) * cell, (origin[1] + y as i64) * cell, (origin[2] + z as i64) * cell];
                    for (k, d) in DOP_DIRS.iter().enumerate() {
                        let (mut mn, mut mx) = (0i64, 0i64);
                        for a in 0..3 {
                            let (p, q) = (d[a] * lo[a], d[a] * (lo[a] + cell));
                            mn += p.min(q);
                            mx += p.max(q);
                        }
                        if !(mx > dop[k].0 && mn < dop[k].1) {
                            continue 'cells;
                        }
                    }
                    out.set(x, y, z);
                }
            }
        }
        out
    }

    /// True shape or hull, by flag.
    pub fn voxelize_as(&self, hull: bool, cell: i64, origin: [i64; 3], dims: [usize; 3]) -> Bits3 {
        if hull {
            self.voxelize_hull(cell, origin, dims)
        } else {
            self.voxelize(cell, origin, dims)
        }
    }
}
