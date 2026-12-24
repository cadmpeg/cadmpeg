// SPDX-License-Identifier: Apache-2.0
//! The face in another occurrence that starts an Extrude or ends a side of it.

use cadmpeg_ir::transform::Transform;
use serde::{Deserialize, Serialize};

use crate::records::feature::input_state::DesignInputEntity;
use crate::records::mesh::DesignOccurrenceKey;
use crate::records::sketch_placement::SketchPlacementMatrix;

const MM_PER_CM: f64 = 10.0;

/// The place of a component in the root component when a pick was made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignOccurrencePlace {
    /// The keys of the occurrences that hold the component, outermost first.
    /// The root component has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) keys: Vec<DesignOccurrenceKey>,
    /// The placement of the component in the root component, in centimetres.
    pub(crate) placement: SketchPlacementMatrix,
}

impl DesignOccurrencePlace {
    /// Whether `self` and `other` name one occurrence. Keys that differ in the
    /// case of ASCII letters are equal.
    pub(crate) fn is_same_occurrence(&self, other: &Self) -> bool {
        self.keys
            .iter()
            .map(DesignOccurrenceKey::identity_key)
            .eq(other.keys.iter().map(DesignOccurrenceKey::identity_key))
    }

    /// The placement in millimetres.
    fn placement_mm(&self) -> Option<Transform> {
        let [mut first, mut second, mut third, _] = self.placement.rows();
        for row in [&mut first, &mut second, &mut third] {
            row[3] *= MM_PER_CM;
        }
        Transform::affine([first, second, third])
    }

    /// The placement of `self` in the component at `frame`, in millimetres.
    pub(crate) fn placement_in(&self, frame: &Self) -> Option<Transform> {
        let inverse = frame.placement_mm()?.try_inverse_affine().ok()?;
        inverse.compose(self.placement_mm()?).ok()
    }
}

/// The face of a body in another occurrence that a start or termination group
/// selects, of another component or of the same one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignExtrudeLimitFace {
    /// The start or termination group.
    pub(crate) group_record_index: u32,
    /// The sole member of the group.
    pub(crate) record_index: u32,
    /// The component that the Extrude works in.
    pub(crate) own: DesignOccurrencePlace,
    /// The component that holds the face.
    pub(crate) target: DesignOccurrencePlace,
    /// The BREP stream whose history holds the face, without its `BREP.`
    /// prefix.
    pub(crate) brep_source: String,
    /// The state of that history that the Extrude enters.
    pub(crate) state_id: i64,
    /// The face in that state, in the frame of its component.
    pub(crate) face: DesignInputEntity,
    /// Whether the face is selected by the names of its recipe, and no cap of
    /// the Extrude confirms it alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) by_own_name: bool,
}
