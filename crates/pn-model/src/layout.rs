//! Layouts: where each part instance sits.

use serde::{Deserialize, Serialize};

/// One placed instance. The placed geometry is
/// `rotate_canonical(mesh, rotation)` translated by
/// `translation * voxel_size`: the rotated part's bounding-box minimum corner
/// sits at voxel `translation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Placement {
    /// Index into `Job::parts`.
    pub part: u32,
    /// Copy index, `0..quantity`.
    pub copy: u32,
    /// Index into the global rotation table.
    pub rotation: u16,
    /// Translation in whole print voxels.
    pub translation: [i32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnplacedReason {
    /// The part cannot fit the build volume in any allowed orientation.
    #[serde(rename = "too_large")]
    TooLarge,
    /// No free position was found once higher-priority parts were placed.
    #[serde(rename = "no_space")]
    NoSpace,
    /// The part could only be placed in a position it could not be removed from.
    #[serde(rename = "not_removable")]
    NotRemovable,
    /// The run was cancelled or ran out of time before the part was tried.
    #[serde(rename = "not_attempted")]
    NotAttempted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnplacedPart {
    pub part: u32,
    pub copy: u32,
    pub reason: UnplacedReason,
    /// Operator-facing explanation.
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub placements: Vec<Placement>,
    pub unplaced: Vec<UnplacedPart>,
}
