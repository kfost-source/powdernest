//! Cache of rotated solids and their voxelizations, keyed by mesh hash,
//! rotation and resolution. Copies of a part, and identical meshes loaded
//! from different files, share entries.

use crate::bits::Bits3;
use crate::vox::Solid;
use pn_model::{Mesh, PartEntry};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct ShapeCache {
    solids: Mutex<HashMap<(String, u16), Arc<Solid>>>,
    solid_bytes: AtomicU64,
    grids: Mutex<HashMap<(String, u16, i64, bool), Arc<Bits3>>>,
    pub hits: AtomicU64,
    pub misses: AtomicU64,
}

/// Budget for cached rotated solids. Voxel grids at the packing-cell size
/// are small and are all kept.
const SOLID_BUDGET_BYTES: u64 = 512 << 20;

fn solid_bytes(s: &Solid) -> u64 {
    (s.v.len() * 24 + s.t.len() * 12 * 3) as u64 + 4096
}

impl ShapeCache {
    pub fn new() -> ShapeCache {
        ShapeCache::default()
    }

    /// The rotated solid for a part (built on demand, bounded cache).
    pub fn solid(&self, part: &PartEntry, rotation: u16) -> Arc<Solid> {
        let key = (part.mesh_hash.clone(), rotation);
        if let Some(s) = self.solids.lock().unwrap().get(&key) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return s.clone();
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        let s = Arc::new(Solid::new(&part.mesh, rotation));
        let bytes = solid_bytes(&s);
        let mut map = self.solids.lock().unwrap();
        if self.solid_bytes.load(Ordering::Relaxed) + bytes > SOLID_BUDGET_BYTES {
            map.clear();
            self.solid_bytes.store(0, Ordering::Relaxed);
        }
        if map.insert(key, s.clone()).is_none() {
            self.solid_bytes.fetch_add(bytes, Ordering::Relaxed);
        }
        s
    }

    /// The whole part voxelized at cell size `cell_nm`.
    pub fn grid(&self, part: &PartEntry, rotation: u16, cell_nm: i64) -> Arc<Bits3> {
        self.grid_as(part, rotation, cell_nm, false)
    }

    /// As `grid`; with `hull` the part's 26-sided hull instead of its true
    /// shape (for jobs that may not nest parts in each other's concavities).
    pub fn grid_as(&self, part: &PartEntry, rotation: u16, cell_nm: i64, hull: bool) -> Arc<Bits3> {
        let key = (part.mesh_hash.clone(), rotation, cell_nm, hull);
        if let Some(g) = self.grids.lock().unwrap().get(&key) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return g.clone();
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        // Build a temporary solid unless one is already cached: keeping one
        // per rotation for every part would cost more than it saves.
        let cached = self.solids.lock().unwrap().get(&(part.mesh_hash.clone(), rotation)).cloned();
        let all = |s: &Solid| {
            let d = s.dims(cell_nm);
            s.voxelize_as(hull, cell_nm, [0, 0, 0], [d[0] as usize, d[1] as usize, d[2] as usize])
        };
        let g = Arc::new(match cached {
            Some(s) => all(&s),
            None => all(&Solid::new(&part.mesh, rotation)),
        });
        self.grids.lock().unwrap().insert(key, g.clone());
        g
    }

    pub fn clear(&self) {
        self.solids.lock().unwrap().clear();
        self.solid_bytes.store(0, Ordering::Relaxed);
        self.grids.lock().unwrap().clear();
    }
}

/// Bounding-box extent in nm of a mesh under a rotation, exactly as
/// `rotate_canonical` would produce it, without building the rotated mesh.
pub fn rotated_extent(mesh: &Mesh, rotation: u16) -> [i64; 3] {
    let m = pn_model::rotation_matrix(rotation);
    let integral = pn_model::rotation::ortho_matrix(rotation).is_some();
    let mut lo = [i64::MAX; 3];
    let mut hi = [i64::MIN; 3];
    for v in &mesh.vertices {
        for r in 0..3 {
            let p = if integral {
                m[r][0] as i64 * v[0] as i64 + m[r][1] as i64 * v[1] as i64 + m[r][2] as i64 * v[2] as i64
            } else {
                (m[r][0] * v[0] as f64 + m[r][1] * v[1] as f64 + m[r][2] * v[2] as f64).round() as i64
            };
            lo[r] = lo[r].min(p);
            hi[r] = hi[r].max(p);
        }
    }
    if mesh.vertices.is_empty() {
        return [0; 3];
    }
    [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]
}

/// Extent in whole print voxels (at least one per axis).
pub fn voxel_dims(extent_nm: [i64; 3], voxel_nm: i64) -> [i32; 3] {
    let f = |e: i64| (((e + voxel_nm - 1) / voxel_nm).max(1)) as i32;
    [f(extent_nm[0]), f(extent_nm[1]), f(extent_nm[2])]
}
