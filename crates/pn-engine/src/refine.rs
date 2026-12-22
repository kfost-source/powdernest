//! Refinement: tighten the coarse layout toward the requested spacing.
//!
//! The search leaves parts on packing cells of `k` voxels, so gaps are wider
//! than requested. Here each part is slid toward the floor in whole voxels
//! until its keep-out zone meets a neighbour, on a chain of ever finer cell
//! sizes `m` that each divide the one before (k/p, …, 1). On a level every
//! translation is a multiple of `m`, so all parts share one lattice and the
//! conservative keep-out test of `rule.rs` applies unchanged; because the
//! lattices are nested, a layout valid on one level is valid on the next.
//!
//! Only a part's downward-exposed cells are tested at each one-cell step:
//! if the previous step was valid, any new contact must involve a cell the
//! step has just entered.
//!
//! Removability is preserved. Only parts whose escape direction is +Z are
//! moved, and only along Z by a slide that is collision-free at every step,
//! so "no earlier part above me in any shared column" stays true for every
//! pair; parts that escape sideways are left alone and nothing may slide
//! into their escape path. The same holds for parts that need several moves
//! (`multistep.rs`): the packer hands over, for every part, the lowest height
//! it may sink to without entering such a path.
//!
//! With `lateral_refine` on, `lateral.rs` also moves parts in any direction,
//! once, on a coarse level. That can change a part's place in the placement
//! order; "earlier" above then means that order (`rank`), not the index.

use crate::bits::Bits3;
use crate::pack::Geometry;
use crate::pipeline::{Control, Stage};
use crate::prep::Prepared;
use crate::rule::{CoarseElement, LinearDiagonalRule, SpacingRule};
use crate::vox::{Solid, Surface};
use pn_model::{Layout, Placement};
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

/// A placed part handed over by the packer, in placement order.
pub struct RItem {
    pub placement: Placement,
    /// Escape direction index: 0 +Z, 1 +X, 2 -X, 3 +Y, 4 -Y, 5 -Z,
    /// 6 several moves.
    pub escape: u8,
    /// Lowest Z the part may sink to, in voxels: the wall margin, or higher
    /// where a multi-step path runs below it.
    pub floor: i64,
}

/// What refinement achieved, for the report.
#[derive(Clone, Debug, Default)]
pub struct RefineStats {
    /// Cell size of the finest level that completed (1 = print resolution);
    /// 0 if no level ran.
    pub finest_level_voxels: i64,
    pub levels_planned: Vec<i64>,
    pub moved_parts: usize,
    pub total_drop_voxels: i64,
    pub stopped_by_time: bool,
    /// A finer level was skipped because its predicted gain was negligible.
    pub stopped_by_gain: bool,
}

struct It {
    part: u32,
    rot: u16,
    esc: u8,
    floor: i64,
    t: [i64; 3],
    dims: [i64; 3],
    solid: Arc<Solid>,
}

/// Successive cell sizes below `k`, each dividing the previous, ending at 1.
pub fn level_chain(k: i64) -> Vec<i64> {
    let mut out = Vec::new();
    let mut m = k;
    while m > 1 {
        let p = (2..=m).find(|p| m % p == 0).unwrap();
        m /= p;
        out.push(m);
    }
    out
}

/// Levels whose parts' footprints total fewer cells than this are cheap and
/// are never skipped by the negligible-gain rule.
const CHEAP_LEVEL_CELLS: f64 = 5.0e8;

const TILE: i64 = 64;
/// Largest whole-part grid (cells) voxelized in one piece for skin extraction.
const WHOLE_LIMIT: i64 = 48_000_000;

struct SkinTile {
    /// Tile origin in the part's cell lattice.
    o: [i64; 3],
    skin: Bits3,
}

/// Downward-exposed cells (occupied, with an empty cell directly below) of a
/// part at cell size `m` voxels, split into tiles.
/// The skin tiles of a part: ready-made when the whole part was voxelized
/// in one piece, or as tile coordinates to be voxelized one at a time when
/// it is too large for that. Building them lazily keeps refinement's memory
/// bounded by the thread count, not by the part's surface area.
enum Tiles {
    Ready(Vec<SkinTile>),
    Lazy { coords: Vec<[i64; 3]>, dm: [i64; 3] },
}

/// Voxelize one tile (given as [tz, ty, tx]) and return its skin, if any.
fn lazy_tile(it: &It, cell_nm: i64, dm: [i64; 3], t: &[i64; 3]) -> Option<SkinTile> {
    let o = [t[2] * TILE, t[1] * TILE, t[0] * TILE];
    let lower = if o[2] > 0 { 1 } else { 0 };
    let d = [(dm[0] - o[0]).min(TILE) as usize, (dm[1] - o[1]).min(TILE) as usize, ((dm[2] - o[2]).min(TILE) + lower) as usize];
    let w = it.solid.voxelize(cell_nm, [o[0], o[1], o[2] - lower], d);
    if !w.any() {
        return None;
    }
    let dd = [w.dims[0], w.dims[1], w.dims[2] - lower as usize];
    let mut skin = Bits3::new(dd);
    let mut any = false;
    for z in 0..dd[2] {
        for y in 0..dd[1] {
            let a = w.row(y, z + lower as usize);
            let s = skin.row(y, z);
            for i in 0..w.wpr {
                let below = if z + lower as usize == 0 { 0 } else { w.d[w.row(y, z + lower as usize - 1) + i] };
                let v = w.d[a + i] & !below;
                skin.d[s + i] = v;
                any |= v != 0;
            }
        }
    }
    any.then_some(SkinTile { o, skin })
}

fn skin_tiles(it: &It, hull: bool, cell_nm: i64, base: &mut Option<(i64, Bits3)>, m: i64) -> Tiles {
    let dm = it.solid.dims(cell_nm);
    let mut out = Vec::new();
    let mut push_from = |w: &Bits3, o: [i64; 3], lower: i64| {
        // `w` holds occupancy with `lower` extra layers below the tile.
        let d = [w.dims[0], w.dims[1], w.dims[2] - lower as usize];
        let mut skin = Bits3::new(d);
        let mut any = false;
        for z in 0..d[2] {
            for y in 0..d[1] {
                let a = w.row(y, z + lower as usize);
                let s = skin.row(y, z);
                for i in 0..w.wpr {
                    let below = if z + lower as usize == 0 { 0 } else { w.d[w.row(y, z + lower as usize - 1) + i] };
                    let v = w.d[a + i] & !below;
                    skin.d[s + i] = v;
                    any |= v != 0;
                }
            }
        }
        if any {
            out.push(SkinTile { o, skin });
        }
    };
    if dm[0] * dm[1] * dm[2] <= WHOLE_LIMIT {
        let whole = it.solid.voxelize_as(hull, cell_nm, [0, 0, 0], [dm[0] as usize, dm[1] as usize, dm[2] as usize]);
        let mut tz = 0;
        while tz < dm[2] {
            let mut ty = 0;
            while ty < dm[1] {
                let mut tx = 0;
                while tx < dm[0] {
                    let lower = if tz > 0 { 1 } else { 0 };
                    let d = [(dm[0] - tx).min(TILE) as usize, (dm[1] - ty).min(TILE) as usize, ((dm[2] - tz).min(TILE) + lower) as usize];
                    let mut w = Bits3::new(d);
                    w.or_from(&whole, [-(tx as isize), -(ty as isize), -((tz - lower) as isize)]);
                    if w.any() {
                        push_from(&w, [tx, ty, tz], lower);
                    }
                    tx += TILE;
                }
                ty += TILE;
            }
            tz += TILE;
        }
        return Tiles::Ready(out);
    }
    if hull {
        // Hull grids this large are not refined further (the option is
        // rare and the hull has no surface triangles to guide the search).
        return Tiles::Ready(out);
    }
    // Large grid: only tiles that can hold downward-facing surface, found
    // from a coarser voxelization of the downward-facing triangles.
    if base.is_none() {
        let mut f = 2;
        while (dm[0] / f + 1) * (dm[1] / f + 1) * (dm[2] / f + 1) > WHOLE_LIMIT / 8 {
            f += 1;
        }
        let bc = cell_nm * f;
        let bd = it.solid.dims(bc);
        let (_, surf) = it.solid.voxelize_ex(bc, [0, 0, 0], [bd[0] as usize, bd[1] as usize, bd[2] as usize], Surface::Down);
        *base = Some((f * m, surf.unwrap()));
    }
    let (bm, surf) = base.as_ref().unwrap();
    let f = bm / m; // fine cells per base cell
    let mut tiles: BTreeSet<[i64; 3]> = BTreeSet::new();
    surf.for_each(|x, y, z| {
        // the base cell and the one above it
        for dz in 0..2i64 {
            let lo = [x as i64 * f, y as i64 * f, (z as i64 + dz) * f];
            for tz in lo[2] / TILE..=(lo[2] + f - 1) / TILE {
                for ty in lo[1] / TILE..=(lo[1] + f - 1) / TILE {
                    for tx in lo[0] / TILE..=(lo[0] + f - 1) / TILE {
                        if tx * TILE < dm[0] && ty * TILE < dm[1] && tz * TILE < dm[2] {
                            tiles.insert([tz, ty, tx]);
                        }
                    }
                }
            }
        }
    });
    Tiles::Lazy { coords: tiles.into_iter().collect(), dm }
}

pub(crate) fn dilate_elem(b: &Bits3, elem: &CoarseElement) -> Bits3 {
    match elem {
        CoarseElement::CubeCross { cube, cross } => b.dilate_cube_cross(*cube as usize, *cross as usize),
        CoarseElement::Offsets(list) => {
            let mut out = Bits3::new(b.dims);
            for o in list {
                out.or_from(b, [o[0] as isize, o[1] as isize, o[2] as isize]);
            }
            out
        }
    }
}

pub fn run(prep: &Prepared, geo: &Geometry, items: Vec<RItem>, ctl: &Control, deadline_s: f64) -> (Vec<Placement>, RefineStats) {
    let plain = refine(prep, geo, &items, ctl, deadline_s, false);
    // A sideways move could cross the way out of a part that needs several
    // moves (escape 6); `floor` guards those ways against Z slides only.
    if !prep.params.tuning.lateral_refine || items.iter().any(|i| i.escape > 5) || ctl.cancelled() || ctl.elapsed() > deadline_s {
        return plain;
    }
    // Sideways moves lower the layout on their own level, but may fill the
    // room a high part would have dropped into on a finer one. So the plain
    // result is kept unless the other is better in the end.
    let other = refine(prep, geo, &items, ctl, deadline_s, true);
    let score = |placements: &Vec<Placement>| {
        let m = crate::metrics::layout_metrics(prep, &Layout { placements: placements.clone(), unplaced: Vec::new() });
        (m.build_height_voxels, m.mean_part_height_mm)
    };
    let (a, b) = (score(&plain.0), score(&other.0));
    if b.0 < a.0 || (b.0 == a.0 && b.1 < a.1) {
        other
    } else {
        plain
    }
}

fn refine(prep: &Prepared, geo: &Geometry, items: &[RItem], ctl: &Control, deadline_s: f64, lateral: bool) -> (Vec<Placement>, RefineStats) {
    let params = &prep.params;
    let v = prep.grid.voxel_nm;
    let margin = params.wall_margin_voxels as i64;
    let rule = LinearDiagonalRule { gap_linear: params.gap_linear_voxels as i64, gap_diagonal: params.gap_diagonal_voxels as i64 };
    let hull = !params.nest_in_concavities;
    let chain = level_chain(geo.k);
    let mut stats = RefineStats { levels_planned: chain.clone(), ..Default::default() };
    let mut its: Vec<It> = items
        .iter()
        .map(|r| {
            let p = &r.placement;
            let part = &prep.job.parts[p.part as usize];
            let solid = prep.cache.solid(part, p.rotation);
            let dims = solid.dims(v);
            It { part: p.part, rot: p.rotation, esc: r.escape, floor: r.floor.max(margin), t: [p.translation[0] as i64, p.translation[1] as i64, p.translation[2] as i64], dims, solid }
        })
        .collect();
    let n = its.len();
    let grid_hi = [prep.grid.dims[0] as i64, prep.grid.dims[1] as i64, prep.grid.dims[2] as i64];
    let mut moved = vec![false; n];
    // Place of each part in the placement order.
    let mut rank: Vec<usize> = (0..n).collect();
    let mut parent = geo.k;
    let start = ctl.elapsed();
    let top = |its: &[It]| its.iter().map(|i| i.t[2] + i.dims[2]).max().unwrap_or(0);
    // (cell size, build height gained) of the last completed level
    let mut last_gain: Option<(i64, i64)> = None;
    // Sideways moves run once: on the first level, or if its grid would be
    // too large on the packing cells themselves, before any slide.
    let lateral_at = if lateral { chain.first().copied().into_iter().chain([geo.k]).find(|&m| lateral_fits(prep, &its, m)) } else { None };
    if lateral_at == Some(geo.k) {
        lateral_level(prep, &mut its, &mut rank, geo.k, &rule.coarse_element(geo.k), hull, &|| ctl.cancelled() || ctl.elapsed() > deadline_s);
    }
    'levels: for (li, &m) in chain.iter().enumerate() {
        // The slack a level can recover shrinks in proportion to its cell
        // size. Stop when the next level's predicted gain is negligible.
        // A level's work grows with the parts' footprints measured in its
        // cells; cheap levels always run.
        let footprint_cells: f64 = its.iter().map(|i| (i.dims[0] / m + 1) as f64 * (i.dims[1] / m + 1) as f64).sum();
        if let Some((m_last, gain)) = last_gain {
            let predicted = gain as f64 * m as f64 / m_last as f64;
            if footprint_cells > CHEAP_LEVEL_CELLS && gain > 0 && predicted < params.tuning.refine_min_gain as f64 * top(&its).max(1) as f64 {
                stats.stopped_by_gain = true;
                break;
            }
        }
        let height_before = top(&its);
        let cell_nm = m * v;
        let elem = rule.coarse_element(m);
        let r = elem.reach();
        // Slack left by the level above: its keep-out rounding plus two cells.
        let parent_elem_reach = rule.coarse_element(parent).reach();
        let jcap = (((parent_elem_reach + 3) * parent) / m + 2).min(96);
        let reach_vox = (r + 1) * m;
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|&i| (its[i].t[2], i));
        let mut bases: HashMap<(u32, u16), Option<(i64, Bits3)>> = HashMap::new();
        for (oi, &ai) in order.iter().enumerate() {
            if ctl.cancelled() || ctl.elapsed() > deadline_s {
                stats.stopped_by_time = !ctl.cancelled();
                break 'levels;
            }
            if its[ai].esc != 0 {
                continue;
            }
            let mut tiles: Option<Tiles> = None;
            // Repeat while the part falls freely through the whole range.
            for _ in 0..64 {
                let a = &its[ai];
                let floor_j = (a.t[2] - a.floor) / m;
                let jmax = jcap.min(floor_j);
                if jmax <= 0 {
                    break;
                }
                let (alo, ahi) = (a.t, [a.t[0] + a.dims[0], a.t[1] + a.dims[1], a.t[2] + a.dims[2]]);
                let sweep_lo_z = alo[2] - jmax * m;
                // Nothing may slide into the escape path of a part that
                // leaves sideways and was placed later.
                let mut barred = false;
                for (bi, b) in its.iter().enumerate() {
                    // (-Z exits cannot be crossed by a slide; multi-step
                    // paths are guarded by the floor.)
                    if rank[bi] <= rank[ai] || b.esc == 0 || b.esc >= 5 {
                        continue;
                    }
                    let (mut blo, mut bhi) = (b.t, [b.t[0] + b.dims[0], b.t[1] + b.dims[1], b.t[2] + b.dims[2]]);
                    match b.esc {
                        1 => bhi[0] = grid_hi[0],
                        2 => blo[0] = 0,
                        3 => bhi[1] = grid_hi[1],
                        _ => blo[1] = 0,
                    }
                    if alo[0] < bhi[0] && blo[0] < ahi[0] && alo[1] < bhi[1] && blo[1] < ahi[1] && sweep_lo_z < bhi[2] && blo[2] < ahi[2] {
                        barred = true;
                        break;
                    }
                }
                if barred {
                    break;
                }
                let neigh: Vec<usize> = (0..n)
                    .filter(|&bi| {
                        if bi == ai {
                            return false;
                        }
                        let b = &its[bi];
                        let bhi = [b.t[0] + b.dims[0], b.t[1] + b.dims[1], b.t[2] + b.dims[2]];
                        b.t[0] - reach_vox < ahi[0]
                            && alo[0] - reach_vox < bhi[0]
                            && b.t[1] - reach_vox < ahi[1]
                            && alo[1] - reach_vox < bhi[1]
                            && b.t[2] - reach_vox < ahi[2]
                            && sweep_lo_z - reach_vox < bhi[2]
                    })
                    .collect();
                let slide = if neigh.is_empty() {
                    jmax
                } else {
                    if tiles.is_none() {
                        let base = bases.entry((a.part, a.rot)).or_insert(None);
                        tiles = Some(skin_tiles(a, hull, cell_nm, base, m));
                    }
                    let bound = AtomicI64::new(jmax);
                    let its_ref = &its;
                    let elem_ref = &elem;
                    let test_tile = |tile: &SkinTile| {
                        let j_now = bound.load(Ordering::Relaxed);
                        if j_now <= 0 {
                            return;
                        }
                        let d = tile.skin.dims;
                        let ro = [tile.o[0] - r, tile.o[1] - r, tile.o[2] - j_now - r];
                        let rd = [d[0] + 2 * r as usize, d[1] + 2 * r as usize, d[2] + (j_now + 2 * r) as usize];
                        // region in world voxels
                        let wlo = [a.t[0] + ro[0] * m, a.t[1] + ro[1] * m, a.t[2] + ro[2] * m];
                        let whi = [wlo[0] + rd[0] as i64 * m, wlo[1] + rd[1] as i64 * m, wlo[2] + rd[2] as i64 * m];
                        let mut occ: Option<Bits3> = None;
                        for &bi in &neigh {
                            let b = &its_ref[bi];
                            let bhi = [b.t[0] + b.dims[0], b.t[1] + b.dims[1], b.t[2] + b.dims[2]];
                            if (0..3).any(|k| b.t[k] >= whi[k] || bhi[k] <= wlo[k]) {
                                continue;
                            }
                            // the same cells in b's lattice
                            let bo = [ro[0] + (a.t[0] - b.t[0]) / m, ro[1] + (a.t[1] - b.t[1]) / m, ro[2] + (a.t[2] - b.t[2]) / m];
                            let w = b.solid.voxelize_as(hull, cell_nm, bo, rd);
                            if w.any() {
                                match occ.as_mut() {
                                    Some(o) => {
                                        for (x, y) in o.d.iter_mut().zip(&w.d) {
                                            *x |= *y;
                                        }
                                    }
                                    None => occ = Some(w),
                                }
                            }
                        }
                        let Some(occ) = occ else { return };
                        let keep = dilate_elem(&occ, elem_ref);
                        let mut limit = j_now;
                        for j in 1..=j_now {
                            if tile.skin.and_any_offset(&keep, [r as isize, r as isize, (j_now + r - j) as isize]) {
                                limit = j - 1;
                                break;
                            }
                        }
                        bound.fetch_min(limit, Ordering::Relaxed);
                    };
                    match tiles.as_ref().unwrap() {
                        Tiles::Ready(v) => v.par_iter().for_each(|t| test_tile(t)),
                        Tiles::Lazy { coords, dm } => coords.par_iter().for_each(|t| {
                            if bound.load(Ordering::Relaxed) > 0 {
                                if let Some(tile) = lazy_tile(a, cell_nm, *dm, t) {
                                    test_tile(&tile);
                                }
                            }
                        }),
                    }
                    bound.load(Ordering::Relaxed)
                };
                if slide <= 0 {
                    break;
                }
                its[ai].t[2] -= slide * m;
                stats.total_drop_voxels += slide * m;
                moved[ai] = true;
                if slide < jmax {
                    break;
                }
            }
            if oi % 8 == 0 {
                let frac = (li as f32 + oi as f32 / n.max(1) as f32) / chain.len().max(1) as f32;
                // With sideways moves on, this function runs twice.
                let frac = if params.tuning.lateral_refine { (frac + lateral as u8 as f32) / 2.0 } else { frac };
                let h = its.iter().map(|i| i.t[2] + i.dims[2]).max().unwrap_or(0);
                ctl.report(Stage::Refine, 0.7 + 0.22 * frac, &format!("Tightening gaps ({} µm steps)", m * v / 1000), n, prep.grid.vox_to_mm(h), 0.0, 0);
            }
        }
        // Gain of the slides alone: it predicts what finer slides can add.
        last_gain = Some((m, height_before - top(&its)));
        if lateral_at == Some(m) {
            lateral_level(prep, &mut its, &mut rank, m, &elem, hull, &|| ctl.cancelled() || ctl.elapsed() > deadline_s);
        }
        stats.finest_level_voxels = m;
        parent = m;
    }
    let _ = start;
    stats.moved_parts = moved.iter().filter(|x| **x).count();
    let placements = items
        .iter()
        .zip(&its)
        .map(|(r, it)| Placement { translation: [it.t[0] as i32, it.t[1] as i32, it.t[2] as i32], rotation: it.rot, ..r.placement })
        .collect();
    (placements, stats)
}

/// May `lateral_level` run on cells of `m` voxels within its memory bound?
fn lateral_fits(prep: &Prepared, its: &[It], m: i64) -> bool {
    let margin = prep.params.wall_margin_voxels as i64;
    let usable = [0, 1, 2].map(|a| prep.grid.dims[a] as i64 - 2 * margin);
    let height = its.iter().map(|i| i.t[2] + i.dims[2]).max().unwrap_or(0) - margin;
    let shapes: BTreeMap<(u32, u16), [i64; 3]> = its.iter().map(|i| ((i.part, i.rot), i.dims)).collect();
    crate::lateral::level_fits(m, usable, height, &shapes.into_values().collect::<Vec<_>>())
}

/// Moves in any direction on the lattice of `m` voxels (see `lateral.rs`).
fn lateral_level(prep: &Prepared, its: &mut [It], rank: &mut Vec<usize>, m: i64, elem: &CoarseElement, hull: bool, stop: &dyn Fn() -> bool) {
    use crate::lateral::{Bodies, Body, Item, Pose, Scene, SHAPE_BYTES};
    let margin = prep.params.wall_margin_voxels as i64;
    let usable = [0, 1, 2].map(|a| prep.grid.dims[a] as i64 - 2 * margin);
    let keys: Vec<((u32, u16), Arc<Solid>)> = its.iter().map(|i| ((i.part, i.rot), i.solid.clone())).collect();
    let bodies = Bodies::build(&keys, hull, m * prep.grid.voxel_nm);
    let items: Vec<Item> = its
        .iter()
        .map(|i| {
            let body = bodies.get((i.part, i.rot));
            Item { part: i.part, rot: i.rot, cells: body.mask.count(), body, p: i.t.map(|t| (t - margin) / m), esc: i.esc, vox: i.dims }
        })
        .collect();
    let mut order: Vec<usize> = (0..its.len()).collect();
    order.sort_by_key(|&i| rank[i]);
    let mut sc = Scene { items, order, rank: rank.clone(), m, usable, elem, keep: Bits3::new([0; 3]) };
    let up = |v: i64| (v + m - 1) / m;
    sc.keep = Bits3::new([up(usable[0]) as usize, up(usable[1]) as usize, up(sc.height()) as usize]);
    sc.build_keep();
    // No layout can be lower than its tallest part laid down flat.
    let floor = its.iter().map(|i| prep.fits[i.part as usize].iter().map(|f| f.1[2] as i64).min().unwrap_or(0)).max().unwrap_or(0);
    let cell_nm = m * prep.grid.voxel_nm;
    // Orientations of the parts looked at so far, cleared when over budget
    // (they are rebuilt on demand, so the budget cannot change a result).
    let mut memo: (u64, HashMap<u32, Arc<Vec<Pose>>>) = (0, HashMap::new());
    let mut poses = |part: u32| -> Arc<Vec<Pose>> {
        if let Some(p) = memo.1.get(&part) {
            return p.clone();
        }
        // As many of the part's orientations as the budget holds.
        let mut bytes = 0u64;
        let fits: Vec<(u16, [i32; 3])> = prep.fits[part as usize]
            .iter()
            .copied()
            .take_while(|f| {
                bytes += crate::lateral::body_bytes(f.1.map(|d| (d as i64 + m - 1) / m));
                bytes <= SHAPE_BYTES
            })
            .collect();
        let bytes = bytes.min(SHAPE_BYTES);
        if memo.0 + bytes > SHAPE_BYTES {
            memo = (0, HashMap::new());
        }
        let mesh = &prep.job.parts[part as usize].mesh;
        let out: Arc<Vec<Pose>> =
            Arc::new(fits.par_iter().map(|&(rot, d)| Pose::new(rot, d.map(|x| x as i64), Arc::new(Body::new(&Solid::new(mesh, rot), hull, cell_nm)))).collect());
        memo.0 += bytes;
        memo.1.insert(part, out.clone());
        out
    };
    crate::lateral::improve(&mut sc, floor, prep.params.tuning.lateral_rounds, prep.params.seed, &mut poses, stop);
    for (i, s) in its.iter_mut().zip(&sc.items) {
        i.t = s.p.map(|p| p * m + margin);
        i.esc = s.esc;
        if i.rot != s.rot {
            i.rot = s.rot;
            i.dims = s.vox;
            i.solid = prep.cache.solid(&prep.job.parts[i.part as usize], i.rot);
        }
    }
    *rank = sc.rank;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_chains_divide() {
        assert_eq!(level_chain(40), vec![20, 10, 5, 1]);
        assert_eq!(level_chain(200), vec![100, 50, 25, 5, 1]);
        assert_eq!(level_chain(7), vec![1]);
        assert_eq!(level_chain(1), Vec::<i64>::new());
        for k in 1..300 {
            let mut prev = k;
            for m in level_chain(k) {
                assert_eq!(prev % m, 0);
                prev = m;
            }
            assert!(k == 1 || prev == 1);
        }
    }
}
