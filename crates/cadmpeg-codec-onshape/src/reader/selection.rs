// SPDX-License-Identifier: Apache-2.0
//! The sketch geometry a feature selects.

use cadmpeg_core::json;
use cadmpeg_ir::design::regions::TrimmedUse;
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};
use serde_json::Value;

use super::topology;

/// Curves or points of one sketch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entities {
    pub(super) sketch: SketchId,
    pub(super) entities: Vec<SketchEntityId>,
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

/// A region of a sketch. It serializes as the feature arena's copy.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "kind", rename = "trimmed")]
pub(super) struct TrimmedRegion {
    #[serde(rename = "outer_boundary")]
    pub(super) outer: Vec<RingUse>,
    #[serde(rename = "hole_boundaries")]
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

impl Profile {
    /// The feature arena's copy of the profile.
    pub(super) fn arena(&self) -> Value {
        match self {
            Self::Sketch(sketch) => json!({"kind": "sketch", "value": sketch}),
            Self::Entities(Entities { sketch, entities }) => {
                json!({"kind":"sketch_entities","value":{"sketch":sketch,"entities":entities}})
            }
            Self::Regions { sketch, regions } => {
                json!({"kind":"sketch_regions","value":{"sketch":sketch,"regions":regions}})
            }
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

impl Axis {
    /// The feature arena's copy of the axis.
    pub(super) fn arena(&self) -> Value {
        let mut axis = json!({"origin": topology::point(self.origin),
            "direction": topology::point(self.direction)});
        if let Some((sketch, line)) = &self.line {
            axis["reference"] =
                json!({"kind":"sketch_curves","value":{"sketch":sketch,"curves":[line]}});
        }
        axis
    }
}
