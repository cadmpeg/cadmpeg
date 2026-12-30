// SPDX-License-Identifier: Apache-2.0
//! The frames in which annotation entities state their text and lines.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::ids::DrawingId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::Placement;
use cadmpeg_ir::scalar::{Angle, FiniteVector, FiniteVector3, UnitVector3};
use cadmpeg_ir::transform::Transform;

/// How far a matrix entry that couples the drawing plane and its normal can
/// lie from zero in a transformation that keeps the drawing plane.
const EPS_SHEET_PLANE_COUPLING: f64 = 1.0e-6;

/// The plane of an annotation at depth `depth` whose definition space
/// `transform` places in model space: through the definition-space point
/// `(0, 0, depth)`, with the transformation's first two axes,
/// orthonormalized, as its x and y axes and their cross product as its
/// normal.
pub(super) fn text_plane(transform: Transform, depth: f64) -> Option<Transform> {
    let [first, second, _] = transform.linear_columns().map(FiniteVector3::get);
    let x_axis = UnitVector3::normalized(first)?;
    let y_axis = x_axis.perpendicular_direction(second)?;
    let frame = FrameValue {
        origin: transform.apply_point(Point3::new(0.0, 0.0, depth))?,
        x_axis,
        y_axis,
        z_axis: UnitVector3::normalized(x_axis.as_raw().cross(*y_axis.as_raw()))?,
    };
    Some(frame.to_transform())
}

/// Where the definition space of an annotation lies.
#[derive(Debug, Clone)]
pub(super) enum Frame {
    /// In model space, by this transformation.
    Model(Transform),
    /// On a sheet: this transformation takes definition-space points to
    /// sheet millimetres and the x axis to the direction `turn` radians
    /// counterclockwise of the sheet's.
    Sheet {
        on: DrawingId,
        transform: Transform,
        turn: f64,
        /// Whether the transformation reflects the drawing plane.
        mirrored: bool,
    },
}

impl Frame {
    /// The frame of a definition space that `transform` places on the sheet
    /// `on`, or `None` where it does not keep the drawing plane.
    pub(super) fn sheet(on: DrawingId, transform: Transform) -> Option<Self> {
        let [x_row, y_row, z_row] = transform.affine_rows();
        let flat = [x_row[2], y_row[2], z_row[0], z_row[1]]
            .iter()
            .all(|coupling| coupling.abs() <= EPS_SHEET_PLANE_COUPLING);
        let determinant = x_row[0] * y_row[1] - x_row[1] * y_row[0];
        (flat && determinant != 0.0).then(|| Self::Sheet {
            on,
            transform,
            turn: y_row[0].atan2(x_row[0]),
            mirrored: determinant < 0.0,
        })
    }

    /// The placement of what the annotation shows at depth `depth`, with no
    /// point and no rotation. `None` where the depth gives no finite plane.
    pub(super) fn placement(&self, depth: f64) -> Option<Placement> {
        Some(match self {
            Self::Model(transform) => Placement::plane(text_plane(*transform, depth)?),
            Self::Sheet { on, .. } => Placement::Drawing {
                on: on.clone(),
                at: None,
                rotation: None,
            },
        })
    }

    /// The definition-space point `point`, millimetres, in the frame of
    /// [`Frame::placement`].
    pub(super) fn point(&self, point: [f64; 2]) -> Option<FiniteVector<2>> {
        match self {
            Self::Model(_) => FiniteVector::new(point),
            Self::Sheet { transform, .. } => {
                let [x, y] = point;
                let point = transform.apply_point(Point3::new(x, y, 0.0))?.get();
                FiniteVector::new([point.x, point.y])
            }
        }
    }

    /// The definition-space angle `angle` in the frame of
    /// [`Frame::placement`].
    pub(super) fn angle(&self, angle: f64) -> Option<Angle> {
        Angle::new(match self {
            Self::Model(_) => angle,
            Self::Sheet {
                turn,
                mirrored: true,
                ..
            } => turn - angle,
            Self::Sheet { turn, .. } => turn + angle,
        })
    }

    /// Whether the frame lies on a sheet.
    pub(super) const fn on_sheet(&self) -> bool {
        matches!(self, Self::Sheet { .. })
    }

    /// Whether the frame's transformation reflects. The plane of a reflected
    /// model frame keeps both axes and turns its normal over; on a sheet the
    /// y axis lies clockwise of the x axis.
    pub(super) fn reflects(&self) -> bool {
        match self {
            Self::Model(transform) => transform.orientation().is_some_and(|sign| sign < 0.0),
            Self::Sheet { mirrored, .. } => *mirrored,
        }
    }
}

/// The frame of an annotation, where it has one, and the millimetres of its
/// length unit, where that resolves.
#[derive(Debug, Clone)]
pub(super) struct Space {
    pub(super) frame: Option<Frame>,
    pub(super) factor: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::{text_plane, Frame};
    use cadmpeg_ir::pmi::Placement;
    use cadmpeg_ir::transform::Transform;

    fn sheet() -> cadmpeg_ir::ids::DrawingId {
        crate::ids::drawing(&crate::ids::Stem::directory(1_u32))
    }

    #[test]
    fn a_turned_sheet_frame_turns_and_moves_its_points() {
        let (sine, cosine) = 0.5_f64.sin_cos();
        let transform = Transform::affine([
            [cosine, -sine, 0.0, 10.0],
            [sine, cosine, 0.0, 20.0],
            [0.0, 0.0, 1.0, 5.0],
        ])
        .unwrap();
        let frame = Frame::sheet(sheet(), transform).unwrap();
        let [x, y] = frame.point([3.0, 4.0]).unwrap().get();
        assert!((x - (10.0 + 3.0 * cosine - 4.0 * sine)).abs() < 1.0e-12);
        assert!((y - (20.0 + 3.0 * sine + 4.0 * cosine)).abs() < 1.0e-12);
        assert!((frame.angle(0.25).unwrap().get() - 0.75).abs() < 1.0e-12);
        assert!(matches!(
            frame.placement(5.0),
            Some(Placement::Drawing { .. })
        ));
    }

    #[test]
    fn a_tilted_transformation_gives_no_sheet_frame() {
        let tilted = Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
        ])
        .unwrap();
        assert!(Frame::sheet(sheet(), tilted).is_none());
    }

    /// Under `x -> -x` the direction at the angle `a` goes to `pi - a`.
    #[test]
    fn a_mirrored_sheet_frame_turns_its_angles_the_other_way() {
        let mirror = Transform::affine([
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        let frame = Frame::sheet(sheet(), mirror).unwrap();
        assert!(frame.reflects());
        let angle = frame.angle(0.25).unwrap().get();
        assert!((angle - (std::f64::consts::PI - 0.25)).abs() < 1.0e-12);
        assert_eq!(frame.point([1.0, 2.0]).unwrap().get(), [-1.0, 2.0]);
    }

    /// The strokes of a text are combinations of the images of the
    /// definition-space x and y axes, so the plane of a reflecting
    /// transformation keeps both.
    #[test]
    fn the_plane_of_a_reflection_keeps_the_images_of_both_axes() {
        let mirror = Transform::affine([
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        let plane = text_plane(mirror, 3.0).unwrap();
        let rows = plane.affine_rows();
        assert_eq!([rows[0][0], rows[1][0], rows[2][0]], [-1.0, 0.0, 0.0]);
        assert_eq!([rows[0][1], rows[1][1], rows[2][1]], [0.0, 1.0, 0.0]);
        assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [0.0, 0.0, 3.0]);
    }
}
