//! PowderNest independent verifier.
//!
//! Takes a layout and the original meshes and checks, from scratch and at
//! print-voxel resolution: bookkeeping, containment, the spacing rule and
//! removability. It shares the data model with the rest of the system and
//! nothing else: it has its own rotation code, its own exact voxelizer and
//! its own statement of the spacing rule. A layout is a result only once
//! `verify` returns `pass == true`.

pub mod bitvol;
pub mod path;
pub mod removal;
pub mod solid;
pub mod spacing;

use bitvol::BitVol;
use pn_model::{Job, Layout, Params};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use solid::{Level, Solid};
use spacing::Element;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

/// One (part, rotation) at one voxel size, voxelized lazily at three cell
/// sizes: 1, 8 and 64 print voxels.
pub struct Shape {
    pub solid: Solid,
    pub voxel_nm: i64,
    levels: [OnceLock<Level>; 3],
}

impl Shape {
    pub fn new(mesh: &pn_model::Mesh, rotation: u16, voxel_nm: i64) -> Shape {
        Shape { solid: Solid::from_mesh(mesh, rotation), voxel_nm, levels: [OnceLock::new(), OnceLock::new(), OnceLock::new()] }
    }

    /// The level with cells of `m` print voxels; `m` must be 1, 8 or 64.
    pub fn level(&self, m: i64) -> &Level {
        let i = match m {
            1 => 0,
            8 => 1,
            64 => 2,
            _ => panic!("unsupported verifier level {m}"),
        };
        self.levels[i].get_or_init(|| Level::new(&self.solid, self.voxel_nm, m))
    }
}

/// A placed instance.
pub struct Inst {
    pub part: u32,
    pub copy: u32,
    pub shape: Arc<Shape>,
    /// Translation in print voxels.
    pub t: [i64; 3],
    /// Extent in print voxels.
    pub dims: [i64; 3],
}

impl Inst {
    pub fn lo(&self) -> [i64; 3] {
        self.t
    }
    /// Exclusive upper corner in print voxels.
    pub fn hi(&self) -> [i64; 3] {
        [self.t[0] + self.dims[0], self.t[1] + self.dims[1], self.t[2] + self.dims[2]]
    }

    /// Occupancy at cell size `m` over a box of cells in the instance's own
    /// lattice (cell c covers print voxels `t + c·m .. t + (c+1)·m`).
    pub fn cells(&self, m: i64, origin: [i64; 3], dims: [usize; 3]) -> BitVol {
        self.shape.level(m).extract(&self.shape.solid, origin, dims)
    }

    /// This instance's occupancy at cell size `m`, resampled conservatively
    /// into another instance's lattice (translation `a_t`): a cell is set if
    /// any of this instance's cells overlaps it.
    pub fn resampled(&self, m: i64, a_t: [i64; 3], origin: [i64; 3], dims: [usize; 3]) -> BitVol {
        let mut q0 = [0i64; 3];
        let mut unaligned = [false; 3];
        let mut ed = dims;
        for k in 0..3 {
            let off = a_t[k] + origin[k] * m - self.t[k];
            q0[k] = off.div_euclid(m);
            unaligned[k] = off.rem_euclid(m) != 0;
            if unaligned[k] {
                ed[k] += 1;
            }
        }
        let mut v = self.cells(m, q0, ed);
        for k in 0..3 {
            if unaligned[k] {
                let tmp = v.clone();
                v.shift_or(&tmp, k, -1);
            }
        }
        if ed != dims {
            v = v.crop(dims[0], dims[1], dims[2]);
        }
        v
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Violation {
    /// "bookkeeping", "containment", "spacing" or "removability".
    pub check: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemovalStep {
    pub part: u32,
    pub copy: u32,
    /// "+Z", "-X" … for a single straight move; "multi-step +Z" when the
    /// part first has to be moved along `waypoints` and then leaves that way.
    pub direction: String,
    /// Only for a multi-step removal: the part's translation in print voxels
    /// where it stands and at each change of direction. The moves between
    /// them are parallel to an axis; the last one, along `direction`, starts
    /// at the last point.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waypoints: Vec<[i64; 3]>,
}

impl RemovalStep {
    /// Straight moves needed to take the part out.
    pub fn moves(&self) -> usize {
        self.waypoints.len().max(1)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VerifySeconds {
    pub setup: f64,
    pub containment: f64,
    pub spacing: f64,
    pub gaps: f64,
    pub removability: f64,
    pub total: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerifyReport {
    pub pass: bool,
    pub bookkeeping_ok: bool,
    pub containment_ok: bool,
    pub spacing_ok: bool,
    /// `false` also when the check could not be run.
    pub removability_ok: bool,
    pub cancelled: bool,
    pub placed: usize,
    pub requested: usize,
    /// Top of the highest part, in print voxels from the floor of the volume.
    pub height_voxels: i64,
    pub gap_linear_requested: u32,
    pub gap_diagonal_requested: u32,
    /// Smallest number of empty voxels between two parts on a common axis
    /// line. `None`: no pair is closer than the requested gap plus
    /// `gap_search_extra` (or the measurement was not run).
    pub min_gap_linear: Option<u32>,
    /// Smallest value of (largest offset component − 1) over diagonal voxel
    /// pairs of different parts. `None` as above.
    pub min_gap_diagonal: Option<u32>,
    pub gap_search_extra: u32,
    pub gaps_measured: bool,
    /// One removal order that was found: each part leaves in a straight line,
    /// or in several (see `RemovalStep`).
    pub removal_order: Vec<RemovalStep>,
    pub violations: Vec<Violation>,
    /// The (part, copy) instances named in the violations: for a spacing
    /// violation the second part of the pair, for containment and
    /// removability the parts themselves.
    #[serde(default)]
    pub offenders: Vec<(u32, u32)>,
    pub seconds: VerifySeconds,
}

#[derive(Clone, Debug)]
pub struct VerifyOptions {
    /// Measure the smallest achieved gaps (a few extra sweeps).
    pub measure_gaps: bool,
    /// How far beyond the requested gap the measurement looks, in voxels.
    pub gap_search_extra: u32,
    pub cancel: Option<Arc<AtomicBool>>,
    /// Budget for cached print-resolution bricks, in MiB.
    pub brick_cache_mb: usize,
}

impl Default for VerifyOptions {
    fn default() -> Self {
        VerifyOptions { measure_gaps: true, gap_search_extra: 32, cancel: None, brick_cache_mb: 256 }
    }
}

fn label(job: &Job, part: u32, copy: u32) -> String {
    match job.parts.get(part as usize) {
        Some(p) => format!("{} copy {}", p.name, copy + 1),
        None => format!("part #{part} copy {}", copy + 1),
    }
}

/// Verify a layout. Runs on the current rayon thread pool.
pub fn verify(job: &Job, params: &Params, layout: &Layout, opts: &VerifyOptions) -> VerifyReport {
    let t_total = Instant::now();
    solid::set_brick_cache_mb(opts.brick_cache_mb);
    let grid = params.grid();
    let cancelled = || opts.cancel.as_ref().map(|c| c.load(Ordering::Relaxed)).unwrap_or(false);
    let mut rep = VerifyReport {
        pass: false,
        bookkeeping_ok: true,
        containment_ok: true,
        spacing_ok: true,
        removability_ok: false,
        cancelled: false,
        placed: layout.placements.len(),
        requested: job.instance_count(),
        height_voxels: 0,
        gap_linear_requested: params.gap_linear_voxels,
        gap_diagonal_requested: params.gap_diagonal_voxels,
        min_gap_linear: None,
        min_gap_diagonal: None,
        gap_search_extra: opts.gap_search_extra,
        gaps_measured: false,
        removal_order: Vec::new(),
        violations: Vec::new(),
        offenders: Vec::new(),
        seconds: VerifySeconds::default(),
    };
    let fail = |rep: &mut VerifyReport, check: &str, message: String| {
        if rep.violations.len() < 200 {
            rep.violations.push(Violation { check: check.to_string(), message });
        }
    };

    // --- Bookkeeping -----------------------------------------------------
    let t0 = Instant::now();
    let mut seen: HashSet<(u32, u32)> = HashSet::new();
    let mut usable = true;
    for p in &layout.placements {
        let Some(part) = job.parts.get(p.part as usize) else {
            fail(&mut rep, "bookkeeping", format!("a placement refers to part #{}, which is not in the job", p.part));
            usable = false;
            continue;
        };
        if p.copy >= part.quantity {
            fail(&mut rep, "bookkeeping", format!("{}: only {} copies were requested", label(job, p.part, p.copy), part.quantity));
            usable = false;
        }
        if !seen.insert((p.part, p.copy)) {
            fail(&mut rep, "bookkeeping", format!("{} is placed more than once", label(job, p.part, p.copy)));
            usable = false;
        }
        if p.rotation >= pn_model::rotation_count(pn_model::RotationMode::Fine45) || !part.rotations(params.rotation_mode).contains(&p.rotation) {
            fail(&mut rep, "bookkeeping", format!("{} uses rotation {}, which is not allowed for this part", label(job, p.part, p.copy), p.rotation));
            usable = false;
        }
    }
    for u in &layout.unplaced {
        let ok = job.parts.get(u.part as usize).map(|p| u.copy < p.quantity).unwrap_or(false);
        if !ok || !seen.insert((u.part, u.copy)) {
            fail(&mut rep, "bookkeeping", format!("{} is listed as unplaced but is unknown or listed twice", label(job, u.part, u.copy)));
            usable = false;
        }
    }
    for (part, copy) in job.instances() {
        if !seen.contains(&(part, copy)) {
            fail(&mut rep, "bookkeeping", format!("{} is neither placed nor listed as unplaced", label(job, part, copy)));
            usable = false;
        }
    }
    if !usable {
        rep.bookkeeping_ok = false;
        rep.containment_ok = false;
        rep.spacing_ok = false;
        rep.seconds.total = t_total.elapsed().as_secs_f64();
        return rep;
    }

    // --- Shapes and instances ---------------------------------------------
    let mut keys: Vec<(u32, u16)> = layout.placements.iter().map(|p| (p.part, p.rotation)).collect();
    keys.sort_unstable();
    keys.dedup();
    let shapes: HashMap<(u32, u16), Arc<Shape>> = keys
        .par_iter()
        .map(|&(part, rot)| ((part, rot), Arc::new(Shape::new(&job.parts[part as usize].mesh, rot, grid.voxel_nm))))
        .collect();
    let insts: Vec<Inst> = layout
        .placements
        .iter()
        .map(|p| {
            let shape = shapes[&(p.part, p.rotation)].clone();
            let dims = shape.solid.dims(grid.voxel_nm);
            Inst { part: p.part, copy: p.copy, shape, t: [p.translation[0] as i64, p.translation[1] as i64, p.translation[2] as i64], dims }
        })
        .collect();
    rep.height_voxels = insts.iter().map(|i| i.hi()[2]).max().unwrap_or(0);
    rep.seconds.setup = t0.elapsed().as_secs_f64();

    // --- Containment ----------------------------------------------------
    let t0 = Instant::now();
    let margin = params.wall_margin_voxels as i64;
    let axis = ["X", "Y", "Z"];
    for i in &insts {
        for k in 0..3 {
            let (lo, hi) = (i.lo()[k], i.hi()[k]);
            if lo < margin || hi > grid.dims[k] as i64 - margin {
                rep.containment_ok = false;
                if !rep.offenders.contains(&(i.part, i.copy)) {
                    rep.offenders.push((i.part, i.copy));
                }
                fail(
                    &mut rep,
                    "containment",
                    format!(
                        "{} occupies voxels {}..{} along {}; the usable range is {}..{}",
                        label(job, i.part, i.copy),
                        lo,
                        hi,
                        axis[k],
                        margin,
                        grid.dims[k] as i64 - margin
                    ),
                );
            }
        }
    }
    rep.seconds.containment = t0.elapsed().as_secs_f64();

    // --- Spacing ----------------------------------------------------------
    let t0 = Instant::now();
    let (gl, gd) = (params.gap_linear_voxels as i64, params.gap_diagonal_voxels as i64);
    let rule = Element::rule(gl, gd);
    let pairs = spacing::candidate_pairs(&insts, rule.reach());
    let bad: Vec<(usize, usize)> = pairs
        .par_iter()
        .filter(|&&(i, j)| !cancelled() && spacing::pair_hits(&insts[i], &insts[j], rule))
        .copied()
        .collect();
    for &(i, j) in &bad {
        let (a, b) = (&insts[i], &insts[j]);
        let what = if spacing::pair_hits(a, b, Element { overlap: true, lin: 0, diag: 0 }) {
            "overlap".to_string()
        } else {
            let lin = spacing::pair_hits(a, b, Element { overlap: false, lin: gl, diag: 0 });
            let diag = spacing::pair_hits(a, b, Element { overlap: false, lin: 0, diag: gd });
            match (lin, diag) {
                (true, true) => format!("are closer than the linear gap ({gl} voxels) and the diagonal gap ({gd} voxels)"),
                (true, false) => format!("are closer than the linear gap ({gl} voxels)"),
                _ => format!("are closer than the diagonal gap ({gd} voxels)"),
            }
        };
        rep.spacing_ok = false;
        if !rep.offenders.contains(&(b.part, b.copy)) && !rep.offenders.contains(&(a.part, a.copy)) {
            rep.offenders.push((b.part, b.copy));
        }
        fail(&mut rep, "spacing", format!("{} and {} {}", label(job, a.part, a.copy), label(job, b.part, b.copy), what));
    }
    rep.seconds.spacing = t0.elapsed().as_secs_f64();

    // --- Smallest achieved gaps ---------------------------------------------
    let t0 = Instant::now();
    if rep.spacing_ok && opts.measure_gaps && !cancelled() {
        let extra = opts.gap_search_extra as i64;
        let mut near = spacing::candidate_pairs(&insts, gl.max(gd) + extra + 1);
        // Closest bounding boxes first: once a small distance is known,
        // every later pair only has to be tested at a smaller radius.
        let box_gap = |&(i, j): &(usize, usize)| -> i64 {
            let (a, b) = (&insts[i], &insts[j]);
            (0..3).map(|k| (a.lo()[k] - b.hi()[k]).max(b.lo()[k] - a.hi()[k]).max(0)).max().unwrap_or(0)
        };
        near.sort_by_key(|p| (box_gap(p), p.0, p.1));
        // Smallest radius r in (g, g+extra+1] at which the element hits any
        // pair; the achieved gap is r - 1. One sweep: each pair is tested
        // just below the best radius known so far and, if it hits, bisected.
        let search = |g: i64, mk: &(dyn Fn(i64) -> Element + Sync)| -> Option<u32> {
            let top = g + extra + 1;
            let best = std::sync::atomic::AtomicI64::new(top + 1);
            near.par_iter().for_each(|&(i, j)| {
                if cancelled() {
                    return;
                }
                let limit = (best.load(Ordering::Relaxed) - 1).min(top);
                if limit <= g || !spacing::pair_hits(&insts[i], &insts[j], mk(limit)) {
                    return;
                }
                let (mut lo, mut hi) = (g, limit); // no hit at lo, hit at hi
                while hi - lo > 1 {
                    let mid = (lo + hi) / 2;
                    if spacing::pair_hits(&insts[i], &insts[j], mk(mid)) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                best.fetch_min(hi, Ordering::Relaxed);
            });
            let b = best.load(Ordering::Relaxed);
            (b <= top).then(|| (b - 1) as u32)
        };
        rep.min_gap_linear = search(gl, &|r| Element { overlap: false, lin: r, diag: 0 });
        rep.min_gap_diagonal = search(gd, &|r| Element { overlap: false, lin: 0, diag: r });
        rep.gaps_measured = !cancelled();
    }
    rep.seconds.gaps = t0.elapsed().as_secs_f64();

    // --- Removability -----------------------------------------------------
    let t0 = Instant::now();
    if rep.spacing_ok && !cancelled() {
        let (order, stuck) = removal::removal_order(&insts, opts.cancel.as_deref());
        if stuck.is_empty() {
            rep.removability_ok = true;
            rep.removal_order = order
                .iter()
                .map(|s| RemovalStep {
                    part: insts[s.inst].part,
                    copy: insts[s.inst].copy,
                    direction: format!("{}{}", if s.path.is_some() { "multi-step " } else { "" }, removal::dir_name(s.dir)),
                    waypoints: s.path.as_ref().map(|p| p.points.clone()).unwrap_or_default(),
                })
                .collect();
        } else if !cancelled() {
            for &i in &stuck {
                rep.offenders.push((insts[i].part, insts[i].copy));
            }
            let names: Vec<String> = stuck.iter().take(12).map(|&i| label(job, insts[i].part, insts[i].copy)).collect();
            fail(
                &mut rep,
                "removability",
                format!(
                    "{} part(s) cannot be taken out by straight moves along the axes once the others are removed, so they may be linked: {}{}",
                    stuck.len(),
                    names.join(", "),
                    if stuck.len() > names.len() { ", …" } else { "" }
                ),
            );
        }
    }
    rep.seconds.removability = t0.elapsed().as_secs_f64();

    rep.cancelled = cancelled();
    rep.pass = rep.bookkeeping_ok && rep.containment_ok && rep.spacing_ok && rep.removability_ok && !rep.cancelled;
    rep.seconds.total = t_total.elapsed().as_secs_f64();
    rep
}
