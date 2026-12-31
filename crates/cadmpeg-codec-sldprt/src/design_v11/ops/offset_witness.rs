// SPDX-License-Identifier: Apache-2.0
//! What the points of an offset dimension, and the solid, show of the offset
//! of an extrude's end from a face.
//!
//! The points run from the face to the end. Points on the travel show a
//! translation along it. Points off the travel, as at a curved face, lie one
//! distance apart along the normal of the face, which shows an offset of the
//! surface. A dimension without points leaves the solid: the end cap lies the
//! distance before or after the plane of the face.

use cadmpeg_ir::design::construction::{
    ConstructionInput, InputRole, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::selection::{Picks, SetSelection};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{Length, UnitVector3};
use cadmpeg_ir::topology::parallel;

use super::super::names::class;
use super::Reader;
use crate::resolved_features::setbacks::MeasuredLength;
use crate::sole;

const EPS_ALONG_SINE: f64 = 1.414_213_208_819_66e-3;
const EPS_LEAN: f64 = 1.0e-3;
const EPS_CAP: f64 = 1.0e-4;
/// The end of an extrude that its end face names, for the first and the second direction.
const END_CAPS: [u32; 2] = [1, 0];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Offset {
    pub(super) beyond: bool,
    pub(super) translated: bool,
}

pub(super) fn measured(measured: &[&MeasuredLength], travel: UnitVector3) -> Option<Offset> {
    sole::unanimous(measured.iter().map(|length| {
        let offset = Point3::from(length.end).vector_from(Point3::from(length.start));
        let direction = UnitVector3::normalized(offset)?;
        let along = offset.dot(*travel.as_raw());
        let lean = direction.as_raw().dot(*travel.as_raw());
        let translated = parallel::directions(travel, direction, EPS_ALONG_SINE).is_some();
        let offsets = length.spans_value() || length.fits(along.abs());
        (offsets && lean.abs() > EPS_LEAN).then(|| Offset {
            beyond: lean > 0.0,
            translated: translated || !length.spans_value(),
        })
    }))?
}

/// The side that points of an earlier value of the offset show where they lie on the travel.
pub(super) fn earlier(measured: &[&MeasuredLength], travel: UnitVector3) -> Option<Offset> {
    sole::unanimous(measured.iter().map(|length| {
        let offset = Point3::from(length.end).vector_from(Point3::from(length.start));
        let direction = UnitVector3::normalized(offset)?;
        parallel::directions(travel, direction, EPS_ALONG_SINE).map(|_| Offset {
            beyond: direction.as_raw().dot(*travel.as_raw()) > 0.0,
            translated: true,
        })
    }))?
}

/// States that the end lies `along` the travel from the plane that `input` names.
pub(super) fn from_plane(
    input: &mut ConstructionInput,
    normal: UnitVector3,
    travel: UnitVector3,
    along: Dimension<Length>,
) -> Option<()> {
    let reversed = ExtrudeDirection::reversal_against_normal(travel, normal)?;
    input.role = Some(InputRole {
        subject: Subject::Whole,
        relation: Relation::Offset,
    });
    input.value = Some(ScalarDimension::Length(if reversed {
        along.opposite(Length::negated)
    } else {
        along
    }));
    Some(())
}

pub(super) fn solid(
    reader: &Reader<'_>,
    target: &SetSelection,
    travel: UnitVector3,
    distance: f64,
    side: usize,
) -> Option<Offset> {
    let cap = *END_CAPS.get(side)?;
    let source = reader.record.source_value()?;
    let Picks::Named(picks) = &target.picks else {
        return None;
    };
    let [pick] = picks.as_slice() else {
        return None;
    };
    let NativeNameValue::Integers(list) = &pick.native.as_ref()?.value else {
        return None;
    };
    let target = reader
        .context
        .names
        .identities()
        .iter()
        .filter(|identity| {
            identity
                .values
                .iter()
                .copied()
                .map(i64::from)
                .eq(list.iter().copied())
        })
        .map(|identity| height(reader, &identity.target, travel))
        .collect::<Vec<_>>();
    let caps = reader
        .context
        .identities_of_producer(source)
        .iter()
        .filter(|identity| {
            matches!(identity.values[..], [class::END_FACE | class::END_FACE_3INT, _, _, _, end, ..]
                if end == cap)
        })
        .map(|identity| height(reader, &identity.target, travel))
        .collect::<Vec<_>>();
    let beyond = apart(one_height(&target)?, one_height(&caps)?, distance)?;
    Some(Offset {
        beyond,
        translated: true,
    })
}

fn apart(face: f64, cap: f64, distance: f64) -> Option<bool> {
    let step = cap - face;
    (distance > EPS_CAP && (step.abs() - distance).abs() <= EPS_CAP).then_some(step > 0.0)
}

fn one_height(heights: &[Option<f64>]) -> Option<f64> {
    sole::unanimous_by(heights.iter().copied(), |height, first| {
        height
            .zip(*first)
            .is_some_and(|(height, first)| (height - first).abs() <= EPS_CAP)
    })?
}

fn height(reader: &Reader<'_>, face: &FaceId, travel: UnitVector3) -> Option<f64> {
    across(&reader.context.surface_of(face)?.geometry, travel)
}

fn across(geometry: &SurfaceGeometry, travel: UnitVector3) -> Option<f64> {
    let SolvedSurfaceGeometry::Plane(plane) = geometry.solved()? else {
        return None;
    };
    let (_, height) = parallel::planes(
        (Point3::new(0.0, 0.0, 0.0), travel),
        (plane.origin().get(), *plane.frame().axis()),
        EPS_ALONG_SINE,
    )?;
    Some(height)
}

#[cfg(test)]
mod tests {
    use super::{
        earlier, from_plane, measured, ConstructionInput, Dimension, Length, MeasuredLength,
        Offset, Relation, ScalarDimension, UnitVector3,
    };

    #[test]
    fn an_offset_from_a_plane_has_its_sign_along_the_normal_of_the_plane() {
        let offset = |normal| {
            let mut input = ConstructionInput::new();
            let along = Dimension::Literal(Length::new(3.0).unwrap());
            from_plane(&mut input, normal, UnitVector3::Z_AXIS, along)?;
            assert_eq!(input.role.unwrap().relation, Relation::Offset);
            input.value
        };
        let length = |value| {
            Some(ScalarDimension::Length(Dimension::Literal(
                Length::new(value).unwrap(),
            )))
        };
        assert_eq!(offset(UnitVector3::Z_AXIS), length(3.0));
        assert_eq!(offset(UnitVector3::Z_AXIS.negated()), length(-3.0));
        assert_eq!(offset(UnitVector3::X_AXIS), None);
    }

    #[test]
    fn points_of_an_earlier_value_show_a_side_on_the_travel_only() {
        let shown = |end| {
            let length = MeasuredLength {
                name: "D1".into(),
                object: 7,
                start: [0.0; 3],
                end,
                value: 0.5,
            };
            earlier(&[&length], UnitVector3::Z_AXIS).map(|offset| offset.beyond)
        };
        assert_eq!(shown([0.0, 0.0, 0.4]), Some(true));
        assert_eq!(shown([0.0, 0.0, -0.4]), Some(false));
        assert_eq!(shown([0.1, 0.0, 0.4]), None);
    }

    #[test]
    fn the_points_of_an_offset_give_its_side_and_its_kind() {
        let up = UnitVector3::Z_AXIS;
        let offset = |beyond, translated| Some(Offset { beyond, translated });
        let shown = |ends: &[[f64; 3]]| {
            let lengths = ends.iter().map(|end| MeasuredLength {
                name: "D1".into(),
                object: 7,
                start: [0.0; 3],
                end: *end,
                value: 0.5,
            });
            let lengths = lengths.collect::<Vec<_>>();
            measured(&lengths.iter().collect::<Vec<_>>(), up)
        };
        assert_eq!(shown(&[[0.0, 0.0, 0.5]]), offset(true, true));
        assert_eq!(shown(&[[0.0, 0.0, -0.5]]), offset(false, true));
        assert_eq!(shown(&[[0.3, 0.0, 0.4]]), offset(true, false));
        assert_eq!(shown(&[[0.3, 0.0, -0.4]]), offset(false, false));
        assert_eq!(shown(&[[0.2, 0.0, 0.5]]), offset(true, true));
        assert_eq!(shown(&[[0.2, 0.0, -0.5]]), offset(false, true));
        assert_eq!(shown(&[[0.0, 0.0, 0.4]]), None);
        assert_eq!(shown(&[[0.5, 0.0, 0.0]]), None);
        assert_eq!(shown(&[[0.0; 3]]), None);
        assert_eq!(shown(&[]), None);
        assert_eq!(shown(&[[0.0, 0.0, 0.5], [0.0, 0.0, -0.5]]), None);
    }
}
