// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;

use super::super::EPS_DIMENSION_PROJECTION_LINEAR;
use super::driven::measured;
use super::{exact_pair, ExactPair};
use crate::design::dimensions::{
    MeasuredMembers, RepeatedMeasure, ReplacedMeasures, TypedFrameConflicts,
};
use crate::design::sketches::{
    SketchConstraint, SketchConstraintDefinition, SketchEntity, SketchGeometry,
};
use crate::design::test_support::typed_annotation_of;

/// Two lines have the length of the dimension. The typed-reference frame of the
/// dimension names two points, and the dimension relates those points and no
/// line.
#[test]
fn a_typed_frame_states_its_points_where_two_lines_have_the_measured_length() {
    let ExactPair {
        stream,
        placement,
        parameter,
        owner,
        companion,
        points,
        sketch,
        mut entities,
        ..
    } = exact_pair();
    let ends = [points[0].coordinates(), points[1].coordinates()];
    let lines = [("first", 0.0), ("second", 5.0)].map(|(name, shift)| {
        let end = |point: Point2| Point2::new(point.u + shift, point.v);
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
            sketch.clone(),
            SketchGeometry::line(end(ends[0]), end(ends[1])).unwrap(),
        )
    });
    let line_ids = lines
        .iter()
        .map(|line| line.id().clone())
        .collect::<Vec<_>>();
    entities.extend(lines);
    let frame = typed_annotation_of(stream, measured(0, 0.2));
    let project = |frames: &[_]| -> (Vec<SketchConstraint>, TypedFrameConflicts) {
        crate::design::dimensions::project_dimension_constraints(
            &crate::design::dimensions::DimensionConstraintInputs {
                placements: std::slice::from_ref(&placement),
                parameters: std::slice::from_ref(&parameter),
                owners: std::slice::from_ref(&owner),
                pairs: &[],
                groups: &[],
                annotation_frames: frames,
                null_pairs: &[],
                companions: std::slice::from_ref(&companion),
                recipe_records: &[],
                points: &points,
                curves: &[],
                entities: &entities,
            },
            &[],
            &[],
            EPS_DIMENSION_PROJECTION_LINEAR,
        )
    };

    let (unread, conflicts) = project(&[]);
    let [repeated] = unread.as_slice() else {
        panic!("one companion relation: {unread:?}");
    };
    assert!(matches!(
        &repeated.definition,
        SketchConstraintDefinition::RepeatedLength { entities, .. } if *entities == line_ids
    ));
    assert_eq!(conflicts, TypedFrameConflicts::default());

    let (read, conflicts) = project(std::slice::from_ref(&frame));
    let [constraint] = read.as_slice() else {
        panic!("one frame relation: {read:?}");
    };
    assert!(matches!(
        constraint.definition,
        SketchConstraintDefinition::VerticalDistance { .. }
    ));
    assert_eq!(constraint.native_ref.as_deref(), Some(frame.id.as_str()));
    assert_eq!(
        conflicts,
        TypedFrameConflicts {
            kept: Vec::new(),
            replaced: vec![ReplacedMeasures {
                frame: frame.id.clone(),
                measures: [RepeatedMeasure {
                    constraint: repeated.id.as_str().to_owned(),
                    members: MeasuredMembers::Lines(2),
                }]
                .into(),
            }],
        }
    );
}
