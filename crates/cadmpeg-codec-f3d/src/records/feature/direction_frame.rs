// SPDX-License-Identifier: Apache-2.0
//! The frame of the numbers of a point-direction or point-data record.

use crate::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;
use serde::{Deserialize, Serialize};

/// Largest distance, in centimetres, between the origins of two poses that give
/// one frame.
const EPS_SAME_POSE_ORIGIN_CM: f64 = 1.0e-9;
/// Largest distance between the unit axes of two poses that give one frame.
const EPS_SAME_POSE_AXIS: f64 = 1.0e-12;

/// A locator that a point-direction or point-data record names, and the pose of its
/// component in the root component, in centimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignDirectionLocator {
    pub(crate) record_index: u32,
    pub(crate) pose: SketchPlacementMatrix,
}

/// The frame of the stored position and vector, from the two references that
/// follow the inputs of the record.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DesignDirectionFrame {
    /// Both references are null: the component that owns the scope.
    #[default]
    Owner,
    /// The locator of the owner names no operation table: the numbers are
    /// used in the frame of the owner without a turn.
    Unplaced { owner: u32, source: u32 },
    /// The component of `source`. `owner` is the component that owns the scope.
    /// `assumed` marks a type version or a locator form whose poses are assumed
    /// to give the frame.
    Located {
        owner: Box<DesignDirectionLocator>,
        source: Box<DesignDirectionLocator>,
        #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
        assumed: bool,
    },
    /// The record names no locators: no bytes follow a complete input run, the
    /// run is not complete, or the bytes of an older type version hold no
    /// reference pair.
    Unstated,
    /// The references or their locators are not read.
    Unread,
}

impl DesignDirectionFrame {
    /// The transform from this frame into that of the component that owns the
    /// scope, in centimetres, where the stored poses give another frame.
    fn owner_transform(&self) -> Option<Transform> {
        let Self::Located { owner, source, .. } = self else {
            return None;
        };
        let owner = Transform::from_matrix(owner.pose.rows())?;
        let source = Transform::from_matrix(source.pose.rows())?;
        if owner.agrees_with(source, EPS_SAME_POSE_ORIGIN_CM, EPS_SAME_POSE_AXIS) {
            return None;
        }
        owner.try_inverse_affine().ok()?.compose(source).ok()
    }

    /// Whether the stored poses change a number of this frame.
    pub(crate) fn moves(&self) -> bool {
        self.owner_transform().is_some()
    }

    /// The point `stored`, in centimetres, in the frame of the component that
    /// owns the scope. Without two poses it is the stored point.
    pub(crate) fn point(&self, stored: [FiniteReal; 3]) -> Option<[FiniteReal; 3]> {
        let Some(transform) = self.owner_transform() else {
            return Some(stored);
        };
        let [x, y, z] = stored.map(FiniteReal::get);
        let point = transform.apply_point(Point3::new(x, y, z))?.get();
        reals([point.x, point.y, point.z])
    }

    /// The vector `stored` in the frame of the component that owns the scope.
    /// Without two poses it is the stored vector.
    pub(crate) fn vector(&self, stored: [FiniteReal; 3]) -> Option<[FiniteReal; 3]> {
        let Some(transform) = self.owner_transform() else {
            return Some(stored);
        };
        let [x, y, z] = stored.map(FiniteReal::get);
        let vector = transform.apply_vector(Vector3::new(x, y, z))?.get();
        reals([vector.x, vector.y, vector.z])
    }
}

fn reals([x, y, z]: [f64; 3]) -> Option<[FiniteReal; 3]> {
    Some([
        FiniteReal::new(x)?,
        FiniteReal::new(y)?,
        FiniteReal::new(z)?,
    ])
}

#[cfg(test)]
mod tests {
    use super::DesignDirectionFrame;
    use crate::test_support::direction_frame::{
        assumed_direction, located_direction, own_direction, root_direction,
    };
    use crate::test_support::reals;
    use cadmpeg_ir::scalar::FiniteReal;

    fn assert_near(actual: Option<[FiniteReal; 3]>, expected: [f64; 3]) {
        let actual = actual.unwrap().map(FiniteReal::get);
        for (value, expected) in actual.into_iter().zip(expected) {
            assert!((value - expected).abs() < 1.0e-12, "{actual:?}");
        }
    }

    /// f3d.md: `inverse(R1) × R2`, the position with the translation and the
    /// vector without it.
    #[test]
    fn two_poses_take_a_point_with_the_translation_and_a_vector_without_it() {
        let point = reals([0.3, 0.5, 0.7]);
        let vector = reals([1.0, 1.2, 1.4]);
        for (frame, own_point, own_vector) in [
            (located_direction(), [5.7, -0.3, -0.5], [1.4, -1.0, -1.2]),
            (assumed_direction(), [5.7, -0.3, -0.5], [1.4, -1.0, -1.2]),
            (root_direction(), [-4.7, 0.7, -0.5], [1.0, 1.4, -1.2]),
        ] {
            assert!(frame.moves());
            assert_near(frame.point(point), own_point);
            assert_near(frame.vector(vector), own_vector);
        }
    }

    #[test]
    fn a_frame_without_another_pose_keeps_the_stored_numbers() {
        let stored = reals([0.3, 0.5, 0.7]);
        let unplaced = DesignDirectionFrame::Unplaced {
            owner: 140,
            source: 141,
        };
        for frame in [
            DesignDirectionFrame::Owner,
            DesignDirectionFrame::Unstated,
            DesignDirectionFrame::Unread,
            unplaced,
            own_direction(),
        ] {
            assert!(!frame.moves());
            assert_eq!(frame.point(stored), Some(stored));
            assert_eq!(frame.vector(stored), Some(stored));
        }
    }
}
