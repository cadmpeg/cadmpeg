// SPDX-License-Identifier: Apache-2.0
//! The sketch geometry a feature selects.

use cadmpeg_ir::design::regions::TrimmedUse;
use cadmpeg_ir::ids::FeatureInputTopologyId;
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};

/// Curves or points of one sketch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entities {
    pub(super) sketch: SketchId,
    pub(super) entities: Vec<SketchEntityId>,
}

/// Faces or edges of a stored state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Picked {
    pub(super) state: FeatureInputTopologyId,
    pub(super) native: String,
    pub(super) ids: Vec<String>,
}

/// The profile of a feature.
#[derive(Debug, Clone)]
pub(super) enum Profile {
    Sketch(SketchId),
    Entities(Entities),
    /// Trimmed regions of one sketch.
    Regions {
        sketch: SketchId,
        regions: Vec<TrimmedRegion>,
    },
}

/// A region of a sketch.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct TrimmedRegion {
    pub(super) outer: Vec<RingUse>,
    pub(super) holes: Vec<Vec<RingUse>>,
}

/// One use of a sketch curve in a ring of a region. The interval runs in the
/// direction of the solved curve.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub(super) struct RingUse {
    pub(super) entity: SketchEntityId,
    #[serde(rename = "parameter_range")]
    pub(super) interval: [f64; 2],
    pub(super) reversed: bool,
}

impl<'a> From<&'a RingUse> for TrimmedUse<'a> {
    fn from(usage: &'a RingUse) -> Self {
        Self {
            entity: &usage.entity,
            interval: usage.interval,
            reversed: usage.reversed,
        }
    }
}

/// A line in model space, in millimetres.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Axis {
    pub(super) origin: [f64; 3],
    pub(super) direction: [f64; 3],
    /// The sketch line it is read from.
    pub(super) line: Option<(SketchId, SketchEntityId)>,
}
