// SPDX-License-Identifier: Apache-2.0
//! The face or the vertex in another occurrence that limits an Extrude.

use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::transform::Transform;
use serde::{Deserialize, Serialize};

use crate::records::feature::input_state::DesignInputEntity;
use crate::records::mesh::DesignOccurrenceKey;
use crate::records::sketch_placement::SketchPlacementMatrix;

use crate::records::DESIGN_LENGTH_TO_MILLIMETRE;

/// The place of a component in the root component when a pick was made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignOccurrencePlace {
    /// The keys of the occurrences that hold the component, outermost first.
    /// The root component has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<DesignOccurrenceKey>,
    /// The placement of the component in the root component, in centimetres.
    pub placement: SketchPlacementMatrix,
}

impl DesignOccurrencePlace {
    pub fn is_same_occurrence(&self, other: &Self) -> bool {
        self.keys
            .iter()
            .map(DesignOccurrenceKey::identity_key)
            .eq(other.keys.iter().map(DesignOccurrenceKey::identity_key))
    }

    fn placement_mm(&self) -> Option<Transform> {
        let [mut first, mut second, mut third, _] = self.placement.rows();
        for row in [&mut first, &mut second, &mut third] {
            row[3] *= DESIGN_LENGTH_TO_MILLIMETRE;
        }
        Transform::affine([first, second, third])
    }

    pub fn placement_in(&self, frame: &Self) -> Option<Transform> {
        let inverse = frame.placement_mm()?.try_inverse_affine().ok()?;
        inverse.compose(self.placement_mm()?).ok()
    }
}

/// The face of a body in another occurrence that a start or termination group
/// selects, of another component or of the same one, or that a member of a profile
/// group selects in another component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignExtrudeLimitFace {
    /// The start, termination or profile group.
    pub group_record_index: u32,
    /// The member of the group.
    pub record_index: u32,
    /// The component that the Extrude works in.
    pub own: DesignOccurrencePlace,
    /// The component that holds the face.
    pub target: DesignOccurrencePlace,
    /// The BREP stream whose history holds the face, without its `BREP.`
    /// prefix.
    pub brep_source: String,
    /// The state of that history that the Extrude enters.
    pub state_id: i64,
    /// The face in that state, in the frame of its component.
    pub face: DesignInputEntity,
    /// Whether the face is selected by the names of its recipe, and no cap of
    /// the Extrude confirms it alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_own_name: bool,
}

/// The vertex of a body in another occurrence that a termination group selects,
/// where a new face of the Extrude lies at the stored offset from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignExtrudeLimitVertex {
    /// The termination group.
    pub group_record_index: u32,
    /// The member of the group.
    pub record_index: u32,
    /// The component that the Extrude works in.
    pub own: DesignOccurrencePlace,
    /// The component that holds the vertex.
    pub target: DesignOccurrencePlace,
    /// The BREP stream whose history holds the vertex, without its `BREP.`
    /// prefix.
    pub brep_source: String,
    /// The state of that history that the Extrude enters.
    pub state_id: i64,
    /// The vertex in that state.
    pub slot: i64,
    /// The position of the vertex in the frame of its component, in millimetres.
    pub position: FinitePoint3,
    /// The distance of the new face from the vertex along the profile normal,
    /// in millimetres.
    pub height: FiniteReal,
}

/// The end of a one-sided Extrude whose termination group selects no face that
/// the design holds, where the end face that the Extrude makes shows it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignExtrudeShownEnd {
    /// The termination group.
    pub group_record_index: u32,
    /// The member of the group.
    pub record_index: u32,
    /// The distance of the end face from the profile plane along the profile
    /// normal, in millimetres.
    pub height: FiniteReal,
}

/// A persistent name that the recipe of a face selection stores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFaceName {
    pub token: String,
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    pub token_integer: u32,
    /// The word after the Design references of the name.
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    pub discriminator: u32,
    /// The Design reference, in the numbers of the design that holds the face.
    pub design_reference: i64,
}

/// The target of a one-sided Extrude that is a face in an occurrence below the
/// root component, where no face of the design that holds the Extrude resolves
/// it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignExtrudeOutsideTarget {
    /// The termination group.
    pub group_record_index: u32,
    /// The member of the group.
    pub record_index: u32,
    /// The component that the Extrude works in.
    pub own: DesignOccurrencePlace,
    /// The component that holds the face.
    pub target: DesignOccurrencePlace,
    /// The names of the face.
    pub names: Vec<DesignFaceName>,
    /// A point of the plane in which the stored step ends, in millimetres in
    /// the frame of the component that the Extrude works in.
    pub end_origin: FinitePoint3,
    /// The normal of this plane.
    pub end_normal: UnitVector3,
}
