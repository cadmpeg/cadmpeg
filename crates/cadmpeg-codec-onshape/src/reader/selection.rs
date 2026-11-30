// SPDX-License-Identifier: Apache-2.0
//! The sketch geometry a feature selects.

use cadmpeg_core::json;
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
    /// Trimmed regions of one sketch, as the arena states them.
    Regions {
        sketch: SketchId,
        regions: Vec<Value>,
    },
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
