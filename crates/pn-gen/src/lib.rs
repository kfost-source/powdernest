//! PowderNest part generator.
//!
//! Produces seeded, reproducible sets of closed triangle meshes for trying the
//! nesting engine and for the automated test and benchmark suite. Every mesh
//! is an ordinary indexed, outward-wound, edge-manifold solid in millimetres
//! with its bounding-box minimum at the origin, and goes through the same
//! import path as a user's file.
//!
//! Output is a pure function of the [`GenSpec`]: the crate carries its own
//! PRNG and its own trigonometry, so the same spec gives the same bits on
//! every platform.

#![forbid(unsafe_code)]

mod fm;
mod mb;
mod plan;
mod prim;
mod rng;
mod sdf;

use serde::{Deserialize, Serialize};

pub use pn_model::RawMesh;

/// The family a generated part belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    Box,
    Cylinder,
    Sphere,
    Cone,
    Torus,
    Boolean,
    Bracket,
    LProfile,
    UProfile,
    Cup,
    OpenShell,
    ThinPlate,
    LongRod,
    Lattice,
    Blob,
    Ring,
    Hook,
    DeepPocket,
}

impl ShapeKind {
    pub const ALL: &'static [ShapeKind] = &[
        ShapeKind::Box,
        ShapeKind::Cylinder,
        ShapeKind::Sphere,
        ShapeKind::Cone,
        ShapeKind::Torus,
        ShapeKind::Boolean,
        ShapeKind::Bracket,
        ShapeKind::LProfile,
        ShapeKind::UProfile,
        ShapeKind::Cup,
        ShapeKind::OpenShell,
        ShapeKind::ThinPlate,
        ShapeKind::LongRod,
        ShapeKind::Lattice,
        ShapeKind::Blob,
        ShapeKind::Ring,
        ShapeKind::Hook,
        ShapeKind::DeepPocket,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            ShapeKind::Box => "box",
            ShapeKind::Cylinder => "cylinder",
            ShapeKind::Sphere => "sphere",
            ShapeKind::Cone => "cone",
            ShapeKind::Torus => "torus",
            ShapeKind::Boolean => "boolean",
            ShapeKind::Bracket => "bracket",
            ShapeKind::LProfile => "l_profile",
            ShapeKind::UProfile => "u_profile",
            ShapeKind::Cup => "cup",
            ShapeKind::OpenShell => "open_shell",
            ShapeKind::ThinPlate => "thin_plate",
            ShapeKind::LongRod => "long_rod",
            ShapeKind::Lattice => "lattice",
            ShapeKind::Blob => "blob",
            ShapeKind::Ring => "ring",
            ShapeKind::Hook => "hook",
            ShapeKind::DeepPocket => "deep_pocket",
        }
    }
}

/// A ready-made mix of parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// Many copies of small simple parts (2-8 % of the smallest build extent).
    ManySmall,
    /// Every shape family, 4-25 %, quantities 1-6.
    Mixed,
    /// 2-5 large concave parts (35-60 %) plus small filler (2-7 %).
    LargeWithFiller,
    /// Rings, hooks, pockets, cups, lattices, thin plates and long rods, 5-40 %.
    Adversarial,
}

impl Preset {
    pub const ALL: &'static [Preset] = &[
        Preset::ManySmall,
        Preset::Mixed,
        Preset::LargeWithFiller,
        Preset::Adversarial,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Preset::ManySmall => "many_small",
            Preset::Mixed => "mixed",
            Preset::LargeWithFiller => "large_with_filler",
            Preset::Adversarial => "adversarial",
        }
    }

    /// Parse the names given by [`Preset::as_str`]. Case, surrounding white
    /// space and `-` versus `_` are not significant.
    pub fn parse(s: &str) -> Option<Preset> {
        let k: String = s
            .trim()
            .chars()
            .map(|c| {
                if c == '-' || c == ' ' {
                    '_'
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect();
        Preset::ALL.iter().copied().find(|p| p.as_str() == k)
    }
}

/// Range of part sizes. The "size" of a part is the largest dimension of its
/// bounding box; a relative size is a fraction of the smallest build-volume
/// extent.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizeRange {
    AbsoluteMm { min: f64, max: f64 },
    RelativeToBuild { min: f64, max: f64 },
}

/// What to generate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GenSpec {
    pub seed: u64,
    pub preset: Preset,
    /// Number of part instances (sum of quantities) to produce. Values above
    /// [`MAX_COUNT`] are treated as `MAX_COUNT`.
    pub count: usize,
    /// `None` = the preset's own default range.
    pub size: Option<SizeRange>,
    /// If set (0..1): keep adding parts until total solid volume / build
    /// volume reaches it; `count` is then ignored and the number of instances
    /// is capped at [`FILL_INSTANCE_CAP`].
    pub target_fill: Option<f64>,
    pub build_volume_mm: [f64; 3],
}

impl GenSpec {
    /// A spec with the preset's default sizes and no fill target.
    pub fn new(seed: u64, preset: Preset, count: usize, build_volume_mm: [f64; 3]) -> GenSpec {
        GenSpec {
            seed,
            preset,
            count,
            size: None,
            target_fill: None,
            build_volume_mm,
        }
    }
}

/// One distinct generated shape and how many copies of it the job holds.
#[derive(Clone, Debug)]
pub struct GeneratedPart {
    /// `<preset>-<index>-<kind>`, e.g. `mixed-017-bracket`.
    pub name: String,
    pub kind: ShapeKind,
    pub quantity: u32,
    pub raw: RawMesh,
    /// Solid volume of one copy, computed from the mesh.
    pub volume_mm3: f64,
}

/// Upper bound on the number of instances when `target_fill` is set.
pub const FILL_INSTANCE_CAP: usize = 5000;

/// Upper bound applied to `GenSpec::count`.
pub const MAX_COUNT: usize = 100_000;

/// Generate the parts described by `spec`. Deterministic: the same spec gives
/// identical output, bit for bit.
///
/// Never panics. Spec values that make no sense are repaired as follows:
/// - a build extent that is not a positive finite number counts as 100 mm,
///   and extents are limited to 0.001 mm .. 100 m;
/// - a size range with `min > max` is swapped; one containing NaN is ignored
///   (the preset's default is used); every size is limited to 90 % of the
///   smallest build extent;
/// - `target_fill` is clamped to 0..1; NaN counts as not set;
/// - `count` above [`MAX_COUNT`] counts as `MAX_COUNT`.
///
/// With an explicit size range, `LargeWithFiller` takes its large parts from
/// the top 40 % of the range and its filler from the bottom 15 %.
///
/// With `target_fill`, the last part is made smaller than its drawn size if
/// that is needed to land on the target (never below the bottom of the size
/// range), so the total stays within about half a percent of the build volume
/// of the target unless the instance cap is reached first.
pub fn generate(spec: &GenSpec) -> Vec<GeneratedPart> {
    plan::generate(spec)
}

/// One shape of the given kind whose largest bounding-box dimension is
/// `size_mm`, with proportions and features drawn from `seed`.
///
/// A size that is not a positive finite number is replaced by 1 mm; sizes are
/// limited to 0.001 mm .. 100 m.
pub fn make_shape(kind: ShapeKind, size_mm: f64, seed: u64) -> RawMesh {
    plan::shape_ex(kind, size_mm, seed, false)
}

/// Signed volume in mm^3 (positive for outward winding).
pub fn mesh_volume_mm3(raw: &RawMesh) -> f64 {
    mb::volume(&raw.positions, &raw.triangles)
}

/// Check that a mesh is a closed, consistently wound, edge-manifold solid:
/// every directed edge appears once and its reverse appears once, no triangle
/// is degenerate, and no two vertices are closer than 1e-6 mm.
pub fn check_watertight(raw: &RawMesh) -> Result<(), String> {
    mb::check(raw)
}
