//! Engine parameters, the printer profile and the build grid.

use crate::{mm_to_nm, MAX_EXTENT_NM, NM_PER_UM};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RotationMode {
    /// Parts keep the orientation they were imported in.
    #[serde(rename = "none")]
    None,
    /// The 24 axis-aligned orientations.
    #[serde(rename = "90deg")]
    Ortho24,
    /// 45 degree Euler steps (a superset of the 24 axis-aligned orientations).
    #[serde(rename = "45deg")]
    Fine45,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Objective {
    /// 1. place every part (else maximise placed volume by priority),
    /// 2. minimise build height, 3. minimise mean part height.
    #[serde(rename = "min_height")]
    MinHeight,
}

/// How parts may sit in the volume. Only free-floating (powder-supported)
/// placement exists; a plate-anchored mode would be added here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlacementMode {
    #[serde(rename = "free_floating")]
    FreeFloating,
}

/// Search controls that are not part of the brief's parameter table. They are
/// recorded in the manifest so a run can be reproduced. The switches that
/// version 1.0.0 did not have load as "off" when a record lacks them, because
/// that is how such a record's run was made; new runs start from `default()`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchTuning {
    /// Target number of packing cells for the search grid.
    pub packing_cells_target: u64,
    /// Stop after this many consecutive search rounds without improvement.
    pub stall_rounds: u32,
    /// Hard cap on search rounds. Used to replay a run that was cut off by
    /// the time budget or by the operator.
    pub max_rounds: Option<u32>,
    /// Run the print-resolution refinement stage.
    pub refine: bool,
    /// Run the improvement search after the first construction pass.
    pub search: bool,
    /// Weight of the cubic height term of the placement score, per cell of
    /// grid height.
    pub height_weight: f32,
    /// Score penalty per cell by which a placement raises the build.
    pub growth_weight: f32,
    /// Cap of the distance field, in cells.
    pub distance_cap: u8,
    /// Candidate positions kept per orientation.
    pub candidates: u32,
    /// Orientations for which the proximity score is computed, chosen by the
    /// lowest position each can reach (0 = all).
    pub proximity_orientations: u32,
    /// The search lifts parts whose top lies within this fraction of the
    /// build height, drawn uniformly between the two values each round.
    pub lift_band_min: f32,
    pub lift_band_max: f32,
    /// Largest share of the placed parts lifted in one round.
    pub lift_limit: f32,
    /// Amplitude of the score noise used to diversify search rounds.
    pub noise: f32,
    /// Share of the time budget the search may use before refinement.
    pub search_time_share: f32,
    /// Budget for cached part spectra, in MiB.
    pub spectrum_cache_mb: u32,
    /// Largest number of copies of one part placed from a single evaluation
    /// of the placement maps (1 = evaluate afresh for every copy).
    pub batch_copies: u32,
    /// Only parts whose largest dimension is at most this fraction of the
    /// smallest build extent are placed in batches; larger parts are always
    /// evaluated one at a time.
    pub batch_max_size: f32,
    /// Prefer a packing cell size that the gap divides into evenly, so the
    /// keep-out zone on the packing grid wastes as little as possible.
    pub gap_aware_cells: bool,
    /// Search by rebuilding the whole layout with a perturbed part order
    /// and keeping the best, instead of lifting and re-inserting the top
    /// parts of one layout.
    pub restart_search: bool,
    /// Fit the work to the time budget before starting: if the planned
    /// number of placement evaluations would not fit, batch every part,
    /// then coarsen the packing grid. The plan uses a fixed nominal speed,
    /// not a measurement, so it is the same on every run.
    pub fit_work_to_budget: bool,
    /// Refinement stops before a finer level whose predicted reduction of
    /// the build height is below this fraction of the build height
    /// (0 = always refine down to single print voxels). Levels that are
    /// cheap to run are never skipped.
    pub refine_min_gain: f32,
    /// Also place parts where they can only leave by several straight moves,
    /// not just where one straight move takes them out. Uses the transform
    /// search (the direct search looks for straight exits only) and leaves
    /// out lateral refinement where a part needs such an exit.
    #[serde(default)]
    pub multi_step_removal: bool,
    /// Most straight moves such a part may need, including the last one.
    pub multi_step_moves: u32,
    /// Refinement may also move parts sideways, turn them and re-place the
    /// highest ones, where that lowers the build.
    #[serde(default)]
    pub lateral_refine: bool,
    /// Rounds of lifting and re-placing the highest parts with some
    /// neighbours during lateral refinement.
    pub lateral_rounds: u32,
    /// Choose the packing grid per job: try a coarse grid first and keep its
    /// layout if every part is placed and the build is as low as the
    /// tallest part allows; otherwise pack on the planned grid.
    #[serde(default)]
    pub adaptive_grid: bool,
    /// Target number of packing cells for that first, coarse grid.
    pub probe_cells_target: u64,
    /// Search the packing grid with direct bit tests around the parts instead
    /// of transforms of the whole build, one evaluation per copy.
    #[serde(default)]
    pub local_update: bool,
    /// A job counts as one of many small parts when no part is larger than
    /// this fraction of the smallest build extent …
    #[serde(default = "default_local_max_size")]
    pub local_max_size: f32,
    /// … and it has at least this many part instances.
    #[serde(default = "default_local_min_parts")]
    pub local_min_parts: u32,
    /// For jobs of many small parts, `local_update` uses up to this many
    /// times `packing_cells_target` cells.
    #[serde(default = "default_local_cells")]
    pub local_cells: f32,
    /// `local_update` also applies to all other jobs …
    #[serde(default)]
    pub local_all_jobs: bool,
    /// … with up to this many times `packing_cells_target` cells.
    #[serde(default = "default_local_other_cells")]
    pub local_other_cells: f32,
}

fn default_local_min_parts() -> u32 {
    200
}

fn default_local_cells() -> f32 {
    16.0
}

fn default_local_other_cells() -> f32 {
    4.0
}

fn default_local_max_size() -> f32 {
    0.1
}

impl Default for SearchTuning {
    fn default() -> Self {
        SearchTuning {
            packing_cells_target: 8_000_000,
            stall_rounds: 2,
            max_rounds: None,
            refine: true,
            search: true,
            height_weight: 12.0,
            growth_weight: 6.0,
            distance_cap: 12,
            candidates: 24,
            proximity_orientations: 0,
            lift_band_min: 0.08,
            lift_band_max: 0.25,
            lift_limit: 0.15,
            noise: 0.35,
            search_time_share: 0.5,
            spectrum_cache_mb: 384,
            batch_copies: 8,
            batch_max_size: 0.1,
            gap_aware_cells: true,
            restart_search: false,
            fit_work_to_budget: true,
            refine_min_gain: 0.002,
            multi_step_removal: false,
            multi_step_moves: 3,
            lateral_refine: true,
            lateral_rounds: 60,
            adaptive_grid: true,
            probe_cells_target: 1_000_000,
            local_update: true,
            local_max_size: default_local_max_size(),
            local_min_parts: default_local_min_parts(),
            local_cells: default_local_cells(),
            local_all_jobs: true,
            local_other_cells: default_local_other_cells(),
        }
    }
}

impl SearchTuning {
    /// Set a tuning value by name (`pnest --tune name=value`).
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        fn p<T: std::str::FromStr>(name: &str, v: &str) -> Result<T, String> {
            v.parse::<T>().map_err(|_| format!("--tune {name}: '{v}' is not a valid value"))
        }
        match name {
            "packing_cells_target" => self.packing_cells_target = p(name, value)?,
            "stall_rounds" => self.stall_rounds = p(name, value)?,
            "refine" => self.refine = p(name, value)?,
            "search" => self.search = p(name, value)?,
            "height_weight" => self.height_weight = p(name, value)?,
            "growth_weight" => self.growth_weight = p(name, value)?,
            "distance_cap" => self.distance_cap = p(name, value)?,
            "candidates" => self.candidates = p(name, value)?,
            "proximity_orientations" => self.proximity_orientations = p(name, value)?,
            "lift_band_min" => self.lift_band_min = p(name, value)?,
            "lift_band_max" => self.lift_band_max = p(name, value)?,
            "lift_limit" => self.lift_limit = p(name, value)?,
            "noise" => self.noise = p(name, value)?,
            "search_time_share" => self.search_time_share = p(name, value)?,
            "spectrum_cache_mb" => self.spectrum_cache_mb = p(name, value)?,
            "batch_copies" => self.batch_copies = p(name, value)?,
            "batch_max_size" => self.batch_max_size = p(name, value)?,
            "gap_aware_cells" => self.gap_aware_cells = p(name, value)?,
            "restart_search" => self.restart_search = p(name, value)?,
            "fit_work_to_budget" => self.fit_work_to_budget = p(name, value)?,
            "refine_min_gain" => self.refine_min_gain = p(name, value)?,
            "multi_step_removal" => self.multi_step_removal = p(name, value)?,
            "multi_step_moves" => self.multi_step_moves = p(name, value)?,
            "lateral_refine" => self.lateral_refine = p(name, value)?,
            "lateral_rounds" => self.lateral_rounds = p(name, value)?,
            "adaptive_grid" => self.adaptive_grid = p(name, value)?,
            "probe_cells_target" => self.probe_cells_target = p(name, value)?,
            "local_update" => self.local_update = p(name, value)?,
            "local_min_parts" => self.local_min_parts = p(name, value)?,
            "local_cells" => self.local_cells = p(name, value)?,
            "local_all_jobs" => self.local_all_jobs = p(name, value)?,
            "local_other_cells" => self.local_other_cells = p(name, value)?,
            "local_max_size" => self.local_max_size = p(name, value)?,
            _ => return Err(format!("--tune: unknown name '{name}'")),
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Params {
    pub voxel_size_um: u32,
    pub build_volume_mm: [f64; 3],
    pub gap_linear_voxels: u32,
    pub gap_diagonal_voxels: u32,
    pub wall_margin_voxels: u32,
    pub rotation_mode: RotationMode,
    pub nest_in_concavities: bool,
    pub objective: Objective,
    #[serde(default = "default_placement_mode")]
    pub placement_mode: PlacementMode,
    pub time_budget_s: f64,
    /// `None` means half of installed RAM, resolved at run time.
    pub memory_budget_gb: Option<f64>,
    /// `None` means the measured-efficient default for the detected CPU.
    #[serde(default)]
    pub threads: Option<u32>,
    pub seed: u64,
    #[serde(default)]
    pub tuning: SearchTuning,
}

fn default_placement_mode() -> PlacementMode {
    PlacementMode::FreeFloating
}

/// A validation failure tied to one input field, worded so the operator can
/// fix it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldError {
    pub field: String,
    pub message: String,
}

fn err(field: &str, message: String) -> FieldError {
    FieldError { field: field.to_string(), message }
}

/// The integer print-voxel grid derived from the parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildGrid {
    pub voxel_nm: i64,
    /// Whole voxels along X, Y, Z: `floor(extent / voxel_size)`.
    pub dims: [i32; 3],
    /// Unusable remainder along each axis, in nm.
    pub remainder_nm: [i64; 3],
}

impl BuildGrid {
    pub fn voxel_mm(&self) -> f64 {
        self.voxel_nm as f64 / 1e6
    }
    /// Convert a voxel count to millimetres.
    pub fn vox_to_mm(&self, voxels: i64) -> f64 {
        voxels as f64 * self.voxel_mm()
    }
    pub fn total_voxels(&self) -> f64 {
        self.dims[0] as f64 * self.dims[1] as f64 * self.dims[2] as f64
    }
}

impl Params {
    /// Defaults from the brief, with the voxel size and build volume taken
    /// from the printer profile.
    pub fn from_profile(p: &PrinterProfile) -> Params {
        Params {
            voxel_size_um: p.voxel_size_um.default,
            build_volume_mm: p.build_volume_mm,
            gap_linear_voxels: 20,
            gap_diagonal_voxels: 20,
            wall_margin_voxels: 0,
            rotation_mode: RotationMode::Ortho24,
            nest_in_concavities: true,
            objective: Objective::MinHeight,
            placement_mode: PlacementMode::FreeFloating,
            time_budget_s: 300.0,
            memory_budget_gb: None,
            threads: None,
            seed: 0,
            tuning: SearchTuning::default(),
        }
    }

    /// The print-voxel grid. Call only on validated parameters.
    pub fn grid(&self) -> BuildGrid {
        let voxel_nm = self.voxel_size_um as i64 * NM_PER_UM;
        let mut dims = [0i32; 3];
        let mut rem = [0i64; 3];
        for a in 0..3 {
            let e = mm_to_nm(self.build_volume_mm[a]);
            dims[a] = (e / voxel_nm) as i32;
            rem[a] = e - dims[a] as i64 * voxel_nm;
        }
        BuildGrid { voxel_nm, dims, remainder_nm: rem }
    }

    /// Physical size of a gap given in voxels, in mm.
    pub fn gap_mm(&self, voxels: u32) -> f64 {
        voxels as f64 * self.voxel_size_um as f64 / 1000.0
    }

    /// Validate every field. An empty result means the parameters are usable.
    pub fn validate(&self, profile: &PrinterProfile) -> Vec<FieldError> {
        let mut out = Vec::new();
        let vr = &profile.voxel_size_um;
        let mut voxel_ok = true;
        if self.voxel_size_um < vr.min || self.voxel_size_um > vr.max {
            voxel_ok = false;
            out.push(err(
                "voxel_size_um",
                format!("Voxel size must be between {} and {} µm for this printer. Enter a value in that range.", vr.min, vr.max),
            ));
        } else if vr.step > 0 && (self.voxel_size_um - vr.min) % vr.step != 0 {
            voxel_ok = false;
            out.push(err(
                "voxel_size_um",
                format!("Voxel size must be a multiple of {} µm starting at {} µm.", vr.step, vr.min),
            ));
        }
        let mut volume_ok = true;
        let axis = ["X", "Y", "Z"];
        for a in 0..3 {
            let e = self.build_volume_mm[a];
            if !e.is_finite() || e <= 0.0 {
                volume_ok = false;
                out.push(err("build_volume_mm", format!("Build volume {} must be a positive number of millimetres.", axis[a])));
            } else if e > profile.max_build_volume_mm || mm_to_nm(e) > MAX_EXTENT_NM {
                volume_ok = false;
                out.push(err(
                    "build_volume_mm",
                    format!("Build volume {} is {} mm; the largest supported extent is {} mm.", axis[a], e, profile.max_build_volume_mm.min(2000.0)),
                ));
            }
        }
        if voxel_ok && volume_ok {
            let g = self.grid();
            for a in 0..3 {
                if g.dims[a] < 1 {
                    out.push(err(
                        "build_volume_mm",
                        format!("Build volume {} is smaller than one voxel. Increase it or reduce the voxel size.", axis[a]),
                    ));
                } else if 2 * self.wall_margin_voxels as i64 >= g.dims[a] as i64 {
                    out.push(err(
                        "wall_margin_voxels",
                        format!(
                            "The wall margin leaves no usable space along {} ({} voxels available). Use a margin below {} voxels.",
                            axis[a],
                            g.dims[a],
                            (g.dims[a] as i64 + 1) / 2
                        ),
                    ));
                }
            }
            let max_dim = *g.dims.iter().max().unwrap() as u32;
            if self.gap_linear_voxels > max_dim {
                out.push(err("gap_linear_voxels", format!("The linear gap is larger than the build volume ({max_dim} voxels). Reduce it.")));
            }
            if self.gap_diagonal_voxels > max_dim {
                out.push(err("gap_diagonal_voxels", format!("The diagonal gap is larger than the build volume ({max_dim} voxels). Reduce it.")));
            }
        }
        if !self.time_budget_s.is_finite() || self.time_budget_s <= 0.0 {
            out.push(err("time_budget_s", "Time budget must be a positive number of seconds.".into()));
        }
        if let Some(m) = self.memory_budget_gb {
            if !m.is_finite() || m < 0.25 {
                out.push(err("memory_budget_gb", "Memory budget must be at least 0.25 GB.".into()));
            }
        }
        if let Some(t) = self.threads {
            if t == 0 || t > 1024 {
                out.push(err("threads", "Thread count must be between 1 and 1024, or left on automatic.".into()));
            }
        }
        if self.tuning.packing_cells_target < 1000 {
            out.push(err("tuning.packing_cells_target", "Packing grid target must be at least 1000 cells.".into()));
        }
        if self.tuning.stall_rounds == 0 {
            out.push(err("tuning.stall_rounds", "Convergence window must be at least 1 round.".into()));
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoxelRange {
    pub min: u32,
    pub max: u32,
    pub step: u32,
    pub default: u32,
}

/// Machine-specific limits and defaults. A different machine is a different
/// profile file, not a code change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrinterProfile {
    pub schema: String,
    pub name: String,
    pub voxel_size_um: VoxelRange,
    pub build_volume_mm: [f64; 3],
    pub max_build_volume_mm: f64,
}

impl PrinterProfile {
    /// The profile compiled into the binary (`profiles/default.json`).
    pub fn builtin() -> PrinterProfile {
        Self::from_json(include_str!("../../../profiles/default.json")).expect("built-in printer profile is valid")
    }

    pub fn from_json(text: &str) -> Result<PrinterProfile, String> {
        let p: PrinterProfile = serde_json::from_str(text).map_err(|e| format!("printer profile is not valid JSON: {e}"))?;
        if !p.schema.starts_with("powdernest.printer-profile/") {
            return Err(format!("unknown printer profile schema '{}'", p.schema));
        }
        let v = &p.voxel_size_um;
        if v.min == 0 || v.min > v.max || v.default < v.min || v.default > v.max {
            return Err("printer profile voxel range is inconsistent".into());
        }
        if p.build_volume_mm.iter().any(|e| !e.is_finite() || *e <= 0.0) {
            return Err("printer profile build volume must be positive".into());
        }
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_validate_and_grid_is_floor() {
        let prof = PrinterProfile::builtin();
        let mut p = Params::from_profile(&prof);
        assert!(p.validate(&prof).is_empty());
        let g = p.grid();
        assert_eq!(g.dims, [6000, 6000, 6000]);
        assert_eq!(g.remainder_nm, [0, 0, 0]);
        p.voxel_size_um = 70;
        let g = p.grid();
        assert_eq!(g.dims, [4285, 4285, 4285]);
        assert_eq!(g.remainder_nm, [50_000, 50_000, 50_000]);
        assert!((p.gap_mm(20) - 1.4).abs() < 1e-12);
    }

    #[test]
    fn bad_values_are_reported_per_field() {
        let prof = PrinterProfile::builtin();
        let mut p = Params::from_profile(&prof);
        p.voxel_size_um = 5;
        p.build_volume_mm = [0.0, 300.0, f64::NAN];
        p.time_budget_s = -1.0;
        let e = p.validate(&prof);
        assert!(e.iter().any(|x| x.field == "voxel_size_um"));
        assert_eq!(e.iter().filter(|x| x.field == "build_volume_mm").count(), 2);
        assert!(e.iter().any(|x| x.field == "time_budget_s"));
        let mut p = Params::from_profile(&prof);
        p.build_volume_mm = [1.0, 1.0, 1.0];
        p.wall_margin_voxels = 10;
        assert!(p.validate(&prof).iter().any(|x| x.field == "wall_margin_voxels"));
    }

    #[test]
    fn params_round_trip_json() {
        let prof = PrinterProfile::builtin();
        let p = Params::from_profile(&prof);
        let s = serde_json::to_string(&p).unwrap();
        let q: Params = serde_json::from_str(&s).unwrap();
        assert_eq!(p, q);
    }
}
