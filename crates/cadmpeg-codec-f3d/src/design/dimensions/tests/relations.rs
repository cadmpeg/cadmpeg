// SPDX-License-Identifier: Apache-2.0
use super::project_dimension_constraints;
use super::sketch_entity;
use super::EPS_DIMENSION_PROJECTION_LINEAR;
use crate::design::decode::parameters::parse_design_parameter_record;
use crate::design::dimensions::exact_atomic_constraint;
use crate::design::dimensions::exact_counted_dimension_relation;
use crate::design::dimensions::exact_offset_constraint;
use crate::design::dimensions::indirect_angular_lines;
use crate::design::sketches::SketchAxis;
use crate::design::sketches::SketchConstraintDefinition;
use crate::design::sketches::SketchEntity;
use crate::design::sketches::SketchGeometry;
use crate::design::test_support::parameter_record;
use crate::record_ids::neutral_sketch_id;
use cadmpeg_f3d_native::ids::neutral_parameter_id_parts;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationOperand;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionLocus;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionLocusGroup;
use cadmpeg_f3d_native::records::parameters::DesignParameterCompanion;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::sketch_geometry::SketchPoint;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::sketch_relations::SketchConstraintKind;
use cadmpeg_f3d_native::records::sketch_relations::SketchRelation;
use cadmpeg_f3d_native::records::sketch_relations::SketchRelationOperand;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::scalar::Length;
use std::collections::HashMap;

#[track_caller]
fn assert_only_equal_entities_are_symmetric(
    first: &SketchEntity,
    axis: &SketchEntity,
    second: &SketchEntity,
    mismatched: SketchGeometry,
) {
    assert!(matches!(
        exact_counted_dimension_relation(&[first, axis, second]),
        Some(SketchConstraintDefinition::Symmetric {
            first: SketchLocus::Entity(ref first_id),
            second: SketchLocus::Entity(ref second_id),
            axis: ref axis_id,
        }) if first_id == first.id() && second_id == second.id() && axis_id == axis.id()
    ));

    let mut other = second.clone();
    other.geometry = mismatched;
    assert!(exact_counted_dimension_relation(&[first, axis, &other]).is_none());
}

#[test]
fn three_member_symmetry_states_project_unique_reflection_axis() {
    let first = sketch_entity(
        "generated:test:point#left",
        SketchGeometry::point(Point2::new(-2.0, 3.0)).unwrap(),
    );
    let axis_entity = sketch_entity(
        "generated:test:line#axis",
        SketchGeometry::line(Point2::new(0.0, -5.0), Point2::new(0.0, 5.0)).unwrap(),
    );
    let second = sketch_entity(
        "generated:test:point#right",
        SketchGeometry::point(Point2::new(2.0, 3.0)).unwrap(),
    );

    for kind in [
        SketchConstraintKind::Concentric,
        SketchConstraintKind::Symmetry,
    ] {
        let definition =
            exact_atomic_constraint(kind, &[&first, &axis_entity, &second], 0.0).unwrap();
        assert!(matches!(
            definition,
            SketchConstraintDefinition::Symmetric {
                first: cadmpeg_ir::design::stated_relation::SketchLocus::Entity(ref first_id),
                second: cadmpeg_ir::design::stated_relation::SketchLocus::Entity(ref second_id),
                axis: ref axis_id,
            } if first_id == first.id()
                && second_id == second.id()
                && axis_id == axis_entity.id()
        ));
    }

    let off_axis = sketch_entity(
        "generated:test:line#off-axis",
        SketchGeometry::line(Point2::new(1.0, -5.0), Point2::new(1.0, 5.0)).unwrap(),
    );
    assert!(exact_atomic_constraint(
        SketchConstraintKind::Concentric,
        &[&first, &off_axis, &second],
        0.0
    )
    .is_none());
    let on_axis = sketch_entity(
        "generated:test:point#on-axis",
        SketchGeometry::point(Point2::new(0.0, 3.0)).unwrap(),
    );
    for kind in [
        SketchConstraintKind::Concentric,
        SketchConstraintKind::Symmetry,
    ] {
        assert!(exact_atomic_constraint(kind, &[&on_axis, &axis_entity, &on_axis], 0.0).is_none());
    }
}

#[test]
fn counted_dimension_groups_resolve_full_circle_symmetry() {
    let first = sketch_entity(
        "generated:test:circle#first",
        SketchGeometry::circle(Point2::new(-3.0, 2.0), Length::new(1.5).unwrap()).unwrap(),
    );
    let axis = sketch_entity(
        "generated:test:line#axis",
        SketchGeometry::line(Point2::new(0.0, -1.0), Point2::new(0.0, 4.0)).unwrap(),
    );
    let second = sketch_entity(
        "generated:test:circle#second",
        SketchGeometry::circle(Point2::new(3.0, 2.0), Length::new(1.5).unwrap()).unwrap(),
    );

    assert_only_equal_entities_are_symmetric(
        &first,
        &axis,
        &second,
        SketchGeometry::circle(Point2::new(3.0, 2.0), Length::new(2.0).unwrap()).unwrap(),
    );
}

#[test]
fn counted_dimension_groups_resolve_bounded_arc_symmetry() {
    let first = sketch_entity(
        "generated:test:arc#first",
        SketchGeometry::arc(
            Point2::new(-3.0, 2.0),
            Length::new(1.5).unwrap(),
            Angle::new(-std::f64::consts::FRAC_PI_4).unwrap(),
            Angle::new(std::f64::consts::FRAC_PI_3).unwrap(),
        )
        .unwrap(),
    );
    let axis = sketch_entity(
        "generated:test:line#axis",
        SketchGeometry::line(Point2::new(0.0, -1.0), Point2::new(0.0, 4.0)).unwrap(),
    );
    let second = sketch_entity(
        "generated:test:arc#second",
        SketchGeometry::arc(
            Point2::new(3.0, 2.0),
            Length::new(1.5).unwrap(),
            Angle::new(2.0 * std::f64::consts::FRAC_PI_3).unwrap(),
            Angle::new(5.0 * std::f64::consts::FRAC_PI_4).unwrap(),
        )
        .unwrap(),
    );

    assert_only_equal_entities_are_symmetric(
        &first,
        &axis,
        &second,
        SketchGeometry::arc(
            Point2::new(3.0, 2.0),
            Length::new(1.5).unwrap(),
            Angle::new(2.0 * std::f64::consts::FRAC_PI_3).unwrap(),
            Angle::new(5.0 * std::f64::consts::FRAC_PI_4 + 0.1).unwrap(),
        )
        .unwrap(),
    );
}

#[test]
fn counted_dimension_groups_resolve_centered_entities() {
    let circle = sketch_entity(
        "generated:test:circle#first",
        SketchGeometry::circle(Point2::new(1.0, 2.0), Length::new(3.0).unwrap()).unwrap(),
    );
    let arc = sketch_entity(
        "generated:test:arc#second",
        SketchGeometry::arc(
            Point2::new(1.0, 2.0),
            Length::new(2.0).unwrap(),
            Angle::new(0.0).unwrap(),
            Angle::new(1.0).unwrap(),
        )
        .unwrap(),
    );
    assert!(matches!(
        exact_counted_dimension_relation(&[&circle, &arc]),
        Some(SketchConstraintDefinition::Concentric { first, second })
            if first == circle.id().clone() && second == arc.id().clone()
    ));

    let coradial = sketch_entity(
        "generated:test:circle#coradial",
        SketchGeometry::circle(Point2::new(1.0, 2.0), Length::new(3.0).unwrap()).unwrap(),
    );
    assert!(matches!(
        exact_counted_dimension_relation(&[&circle, &coradial]),
        Some(SketchConstraintDefinition::Coradial { first, second })
            if first == circle.id().clone() && second == coradial.id().clone()
    ));

    let mut displaced = arc.clone();
    displaced.geometry = SketchGeometry::arc(
        Point2::new(1.0, 2.1),
        Length::new(2.0).unwrap(),
        Angle::new(0.0).unwrap(),
        Angle::new(1.0).unwrap(),
    )
    .unwrap();
    assert!(exact_counted_dimension_relation(&[&circle, &displaced]).is_none());
}

#[test]
fn coincident_relation_projects_one_unique_shared_locus_per_member() {
    let line = sketch_entity(
        "generated:test:line#0",
        SketchGeometry::line(Point2::new(1.0, 2.0), Point2::new(4.0, 2.0)).unwrap(),
    );
    let point = sketch_entity(
        "generated:test:point#0",
        SketchGeometry::point(Point2::new(1.0, 2.0)).unwrap(),
    );
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| {
            crate::design::dimensions::exact_coincident_loci(&[&line, &point], 0.0, decode_ctx)
        })
        .unwrap(),
        Some(SketchConstraintDefinition::CoincidentLoci {
            loci: vec![
                cadmpeg_ir::design::stated_relation::SketchLocus::Start(line.id().clone()),
                cadmpeg_ir::design::stated_relation::SketchLocus::Entity(point.id().clone()),
            ],
        })
    );

    let degenerate = sketch_entity(
        "generated:test:line#degenerate",
        SketchGeometry::line(Point2::new(1.0, 2.0), Point2::new(1.0, 2.0)).unwrap(),
    );
    assert!(crate::test_support::with_decode_context(|decode_ctx| {
        crate::design::dimensions::exact_coincident_loci(&[&degenerate, &point], 0.0, decode_ctx)
    })
    .unwrap()
    .is_none());
    assert!(crate::test_support::with_decode_context(|decode_ctx| {
        crate::design::dimensions::exact_coincident_loci(&[&line, &line], 0.0, decode_ctx)
    })
    .unwrap()
    .is_none());
    assert!(
        exact_atomic_constraint(SketchConstraintKind::Coincident, &[&line, &line], 0.0).is_none()
    );
}

#[test]
fn a_point_at_an_ellipse_center_coincides_with_the_center() {
    let ellipse = sketch_entity(
        "generated:test:ellipse#0",
        SketchGeometry::Curve(PlanarCurve::Ellipse {
            center: cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(1.0, 2.0)).unwrap(),
            major: cadmpeg_ir::scalar::UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [4.0, 3.0]
                .map(|radius| cadmpeg_ir::scalar::PositiveLength::new(radius).unwrap()),
            range: None,
        }),
    );
    let point = sketch_entity(
        "generated:test:point#0",
        SketchGeometry::point(Point2::new(1.0, 2.0)).unwrap(),
    );
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| {
            crate::design::dimensions::exact_coincident_loci(&[&ellipse, &point], 0.0, decode_ctx)
        })
        .unwrap(),
        Some(SketchConstraintDefinition::CoincidentLoci {
            loci: vec![
                SketchLocus::Center(ellipse.id().clone()),
                SketchLocus::Entity(point.id().clone()),
            ],
        })
    );
}

#[test]
fn aggregate_offset_relation_projects_ordered_oriented_pairs() {
    let source_horizontal = sketch_entity(
        "generated:test:line#source-horizontal",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).unwrap(),
    );
    let result_horizontal = sketch_entity(
        "generated:test:line#result-horizontal",
        SketchGeometry::line(Point2::new(2.0, -2.0), Point2::new(8.0, -2.0)).unwrap(),
    );
    let source_vertical = sketch_entity(
        "generated:test:line#source-vertical",
        SketchGeometry::line(Point2::new(0.0, 10.0), Point2::new(0.0, 0.0)).unwrap(),
    );
    let result_vertical = sketch_entity(
        "generated:test:line#result-vertical",
        SketchGeometry::line(Point2::new(2.0, 2.0), Point2::new(2.0, 8.0)).unwrap(),
    );
    let curve = |record_index, secondary_id| SketchRelationOperand::Curve {
        record_index,
        primary_id: u64::from(record_index),
        secondary_id,
    };
    let relation = SketchRelation::try_new(cadmpeg_f3d_native::records::sketch_relations::SketchRelationDraft {
        id: "f3d:native:sketch-relation#0".into(),
        record_index: 10,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("300".to_owned()).unwrap(),
        byte_offset: 0,
        state_offset: 100,
        owner_reference: 1,
        owner_entity_id: Some(cadmpeg_core::text::NonBlankString::new("0_1").unwrap()),
        auxiliary_references: cadmpeg_f3d_native::records::identity::ReferenceRun::located(vec![
            cadmpeg_f3d_native::records::identity::Located {
                value: 0,
                offset: 80,
            },
        ]),
        rectangular_counted_reference_count: None,
        members: ([(1, 25, 3), (2, 40, 5), (3, 55, 1), (4, 70, 1)]
            .into_iter()
            .map(|(record_index, offset, relation_ordinal)| {
                cadmpeg_f3d_native::records::sketch_relations::SketchRelationMember {
                    reference: cadmpeg_f3d_native::records::sketch_relations::SketchRelationReference::Index(
                        record_index,
                    ),
                    offset,
                    relation_ordinal: Some(relation_ordinal),
                }
            })
            .collect::<Vec<_>>())
        .try_into()
        .expect("uniform member resolution"),
        owner_reference_offset: 90,
        definition: cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            0x20_0000_0000,
            None,
        )
        .expect("valid relation definition"),
        entity_genesis: None,
        return_members: ([
            (1, 120, curve(1, 10)),
            (3, 131, curve(3, 30)),
            (2, 142, curve(2, 20)),
            (4, 153, curve(4, 40)),
        ]
        .into_iter()
        .map(|(_record_index, offset, resolved)| {
            cadmpeg_f3d_native::records::sketch_relations::SketchRelationReturnMember {
                reference: cadmpeg_f3d_native::records::sketch_relations::SketchRelationReference::Resolved(
                    resolved,
                ),
                offset,
            }
        })
        .collect::<Vec<_>>())
        .try_into()
        .expect("uniform member resolution"),
        raw_bytes: vec![0; 160],
    })
    .unwrap();
    let projected = HashMap::from([
        (("native", 1), &source_horizontal),
        (("native", 2), &source_vertical),
        (("native", 3), &result_horizontal),
        (("native", 4), &result_vertical),
    ]);

    let definition = exact_offset_constraint(&relation, "native", &projected, 0.0).unwrap();
    let SketchConstraintDefinition::Offset {
        pairs,
        distance,
        parameter,
    } = definition
    else {
        panic!("expected neutral offset constraint")
    };
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0].source, source_horizontal.id().clone());
    assert_eq!(pairs[0].result, result_horizontal.id().clone());
    assert_eq!(pairs[1].source, source_vertical.id().clone());
    assert_eq!(pairs[1].result, result_vertical.id().clone());
    assert!((distance.get() - 2.0).abs() <= 1.0e-9);
    assert!(pairs[0].source_reversed);
    assert!(!pairs[1].source_reversed);
    assert_eq!(parameter, None);

    let mut repeated_pair = relation;
    let mut returned = repeated_pair.return_members().to_vec();
    returned.extend([
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationReturnMember {
            reference:
                cadmpeg_f3d_native::records::sketch_relations::SketchRelationReference::Resolved(
                    curve(1, 10),
                ),
            offset: 0,
        },
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationReturnMember {
            reference:
                cadmpeg_f3d_native::records::sketch_relations::SketchRelationReference::Resolved(
                    curve(3, 30),
                ),
            offset: 0,
        },
    ]);
    repeated_pair
        .try_edit(|draft| {
            draft.return_members = returned.try_into().expect("uniform member resolution");
        })
        .unwrap();
    assert!(exact_offset_constraint(&repeated_pair, "native", &projected, 0.0).is_none());
}

fn stored_offset_relation(state: u64, pairs: &[(u32, u32)]) -> SketchRelation {
    let curves = pairs
        .iter()
        .flat_map(|(source, result)| [*source, *result])
        .map(|record| (record, u64::from(record) * 10))
        .collect::<Vec<_>>();
    offset_relation_of(state, &curves)
}

/// An offset relation with `state` whose two runs list `curves`, each a record
/// index and a secondary identity.
fn offset_relation_of(state: u64, curves: &[(u32, u64)]) -> SketchRelation {
    SketchRelation::try_new(cadmpeg_f3d_native::records::sketch_relations::SketchRelationDraft {
        id: "f3d:native:sketch-relation#0".into(),
        record_index: 10,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("402".to_owned()).unwrap(),
        byte_offset: 0,
        state_offset: 100,
        owner_reference: 1,
        owner_entity_id: Some(cadmpeg_core::text::NonBlankString::new("0_1").unwrap()),
        auxiliary_references: cadmpeg_f3d_native::records::identity::ReferenceRun::located(Vec::new()),
        rectangular_counted_reference_count: None,
        members: (curves
            .iter()
            .zip((25..).step_by(15))
            .map(|((record_index, _), offset)| {
                cadmpeg_f3d_native::records::sketch_relations::SketchRelationMember {
                    reference: cadmpeg_f3d_native::records::sketch_relations::SketchRelationReference::Index(
                        *record_index,
                    ),
                    offset,
                    relation_ordinal: Some(0),
                }
            })
            .collect::<Vec<_>>())
        .try_into()
        .expect("uniform member resolution"),
        owner_reference_offset: 90,
        definition: cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(state, None)
            .expect("valid relation definition"),
        entity_genesis: None,
        return_members: (curves
            .iter()
            .zip((120..).step_by(11))
            .map(|((record_index, secondary_id), offset)| {
                cadmpeg_f3d_native::records::sketch_relations::SketchRelationReturnMember {
                    reference: cadmpeg_f3d_native::records::sketch_relations::SketchRelationReference::Resolved(
                        SketchRelationOperand::Curve {
                            record_index: *record_index,
                            primary_id: u64::from(*record_index),
                            secondary_id: *secondary_id,
                        },
                    ),
                    offset,
                }
            })
            .collect::<Vec<_>>())
        .try_into()
        .expect("uniform member resolution"),
        raw_bytes: vec![0; 160],
    })
    .unwrap()
}

fn offset_test_entity(id: &str, definition: SketchGeometry) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(id).unwrap(),
        SketchId::mint("generated:test:sketch#0").unwrap(),
        definition,
    )
}

#[test]
fn stored_offset_relation_projects_one_concentric_circle_pair() {
    let source = offset_test_entity(
        "generated:test:circle#source",
        SketchGeometry::circle(Point2::new(4.0, -1.0), Length::new(5.0).unwrap()).unwrap(),
    );
    let result = offset_test_entity(
        "generated:test:circle#result",
        SketchGeometry::circle(Point2::new(4.0, -1.0), Length::new(3.5).unwrap()).unwrap(),
    );
    let projected = HashMap::from([(("native", 1), &source), (("native", 2), &result)]);
    let relation = stored_offset_relation(0x20_0000_0000, &[(1, 2)]);

    let Some(SketchConstraintDefinition::Offset {
        pairs,
        distance,
        parameter,
    }) = exact_offset_constraint(&relation, "native", &projected, 0.0)
    else {
        panic!("expected neutral offset constraint")
    };
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].source, source.id().clone());
    assert_eq!(pairs[0].result, result.id().clone());
    assert!(!pairs[0].source_reversed);
    assert!((distance.get() - 1.5).abs() <= 1.0e-9);
    assert_eq!(parameter, None);

    let outward = offset_test_entity(
        "generated:test:circle#outward",
        SketchGeometry::circle(Point2::new(4.0, -1.0), Length::new(6.5).unwrap()).unwrap(),
    );
    let projected = HashMap::from([(("native", 1), &source), (("native", 2), &outward)]);
    let Some(SketchConstraintDefinition::Offset {
        pairs, distance, ..
    }) = exact_offset_constraint(&relation, "native", &projected, 0.0)
    else {
        panic!("expected neutral offset constraint")
    };
    assert!(pairs[0].source_reversed);
    assert!((distance.get() - 1.5).abs() <= 1.0e-9);
}

#[test]
fn stored_offset_relation_projects_a_mixed_line_and_arc_chain() {
    let source_line = offset_test_entity(
        "generated:test:line#source",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).unwrap(),
    );
    let result_line = offset_test_entity(
        "generated:test:line#result",
        SketchGeometry::line(Point2::new(0.0, 2.0), Point2::new(10.0, 2.0)).unwrap(),
    );
    let source_arc = offset_test_entity(
        "generated:test:arc#source",
        SketchGeometry::arc(
            Point2::new(10.0, 5.0),
            Length::new(5.0).unwrap(),
            Angle::new(-std::f64::consts::FRAC_PI_2).unwrap(),
            Angle::new(0.0).unwrap(),
        )
        .unwrap(),
    );
    let result_arc = offset_test_entity(
        "generated:test:arc#result",
        SketchGeometry::arc(
            Point2::new(10.0, 5.0),
            Length::new(3.0).unwrap(),
            Angle::new(-std::f64::consts::FRAC_PI_2).unwrap(),
            Angle::new(0.0).unwrap(),
        )
        .unwrap(),
    );
    let projected = HashMap::from([
        (("native", 1), &source_line),
        (("native", 2), &result_line),
        (("native", 3), &source_arc),
        (("native", 4), &result_arc),
    ]);
    let relation = stored_offset_relation(0x20_0000_0000, &[(1, 2), (3, 4)]);

    let Some(SketchConstraintDefinition::Offset {
        pairs, distance, ..
    }) = exact_offset_constraint(&relation, "native", &projected, 0.0)
    else {
        panic!("expected neutral offset constraint")
    };
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[1].source, source_arc.id().clone());
    assert_eq!(pairs[1].result, result_arc.id().clone());
    assert!(!pairs[0].source_reversed);
    assert!(!pairs[1].source_reversed);
    assert!((distance.get() - 2.0).abs() <= 1.0e-9);

    let far_arc = offset_test_entity(
        "generated:test:arc#far",
        SketchGeometry::arc(
            Point2::new(10.0, 5.0),
            Length::new(2.0).unwrap(),
            Angle::new(-std::f64::consts::FRAC_PI_2).unwrap(),
            Angle::new(0.0).unwrap(),
        )
        .unwrap(),
    );
    let projected = HashMap::from([
        (("native", 1), &source_line),
        (("native", 2), &result_line),
        (("native", 3), &source_arc),
        (("native", 4), &far_arc),
    ]);
    assert!(exact_offset_constraint(&relation, "native", &projected, 0.0).is_none());
}

#[test]
fn a_stored_offset_relation_measures_two_splines() {
    let spline = |id: &str, v: f64| {
        offset_test_entity(
            id,
            SketchGeometry::Curve(PlanarCurve::Nurbs(
                cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    vec![
                        Point2::new(0.0, v),
                        Point2::new(4.0, v),
                        Point2::new(9.0, v),
                    ],
                    None,
                    false,
                )
                .unwrap(),
            )),
        )
    };
    let source = spline("generated:test:spline#source", 0.0);
    let result = spline("generated:test:spline#result", -2.0);
    let projected = HashMap::from([(("native", 1), &source), (("native", 2), &result)]);
    let relation = stored_offset_relation(0x20_0000_0000, &[(1, 2)]);
    let Some(SketchConstraintDefinition::Offset {
        pairs, distance, ..
    }) = exact_offset_constraint(&relation, "native", &projected, 0.0)
    else {
        panic!("expected neutral offset constraint")
    };
    assert_eq!(pairs.len(), 1);
    assert!(pairs[0].source_reversed);
    assert!((distance.get() - 2.0).abs() <= 1.0e-9);
}

#[test]
fn a_stored_offset_relation_can_hold_its_sources_before_its_results() {
    let line = |id: &str, start: [f64; 2], end: [f64; 2]| {
        offset_test_entity(
            &format!("generated:test:line#{id}"),
            SketchGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))
                .unwrap(),
        )
    };
    let bottom = line("bottom", [0.0, 0.0], [45.0, 0.0]);
    let side = line("side", [45.0, 0.0], [45.0, 60.0]);
    let inner_bottom = line("inner-bottom", [0.0, 10.0], [35.0, 10.0]);
    let inner_side = line("inner-side", [35.0, 10.0], [35.0, 60.0]);
    let projected = HashMap::from([
        (("native", 1), &bottom),
        (("native", 2), &side),
        (("native", 3), &inner_bottom),
        (("native", 4), &inner_side),
    ]);
    let grouped = offset_relation_of(0x20_0000_0000, &[(1, 0), (2, 0), (3, 7), (4, 9)]);
    let Some(SketchConstraintDefinition::Offset {
        pairs, distance, ..
    }) = exact_offset_constraint(&grouped, "native", &projected, 0.0)
    else {
        panic!("expected neutral offset constraint")
    };
    assert_eq!(
        pairs
            .iter()
            .map(|pair| (&pair.source, &pair.result))
            .collect::<Vec<_>>(),
        [
            (bottom.id(), inner_bottom.id()),
            (side.id(), inner_side.id()),
        ]
    );
    assert!((distance.get() - 10.0).abs() <= 1.0e-9);

    let consecutive = offset_relation_of(0x20_0000_0000, &[(1, 0), (3, 0), (2, 7), (4, 9)]);
    let Some(SketchConstraintDefinition::Offset { pairs, .. }) =
        exact_offset_constraint(&consecutive, "native", &projected, 0.0)
    else {
        panic!("expected the offset of the consecutive pairs")
    };
    assert_eq!(
        pairs
            .iter()
            .map(|pair| (&pair.source, &pair.result))
            .collect::<Vec<_>>(),
        [
            (bottom.id(), inner_bottom.id()),
            (side.id(), inner_side.id()),
        ]
    );

    let without_a_result = offset_relation_of(0x20_0000_0000, &[(1, 0), (2, 0), (3, 7), (4, 0)]);
    assert!(exact_offset_constraint(&without_a_result, "native", &projected, 0.0).is_none());
    let crossed = offset_relation_of(0x20_0000_0000, &[(1, 0), (2, 0), (4, 9), (3, 7)]);
    assert!(exact_offset_constraint(&crossed, "native", &projected, 0.0).is_none());
}

#[test]
fn single_pair_offsets_require_the_offset_bit_and_a_shared_center() {
    let source = offset_test_entity(
        "generated:test:circle#source",
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(5.0).unwrap()).unwrap(),
    );
    let displaced = offset_test_entity(
        "generated:test:circle#displaced",
        SketchGeometry::circle(Point2::new(0.5, 0.0), Length::new(3.0).unwrap()).unwrap(),
    );
    let projected = HashMap::from([(("native", 1), &source), (("native", 2), &displaced)]);
    let relation = stored_offset_relation(0x20_0000_0000, &[(1, 2)]);
    assert!(exact_offset_constraint(&relation, "native", &projected, 0.0).is_none());

    let source_line = offset_test_entity(
        "generated:test:line#source",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).unwrap(),
    );
    let result_line = offset_test_entity(
        "generated:test:line#result",
        SketchGeometry::line(Point2::new(0.0, 2.0), Point2::new(10.0, 2.0)).unwrap(),
    );
    let projected = HashMap::from([(("native", 1), &source_line), (("native", 2), &result_line)]);
    let perpendicular = stored_offset_relation(0x20, &[(1, 2)]);
    assert!(exact_offset_constraint(&perpendicular, "native", &projected, 0.0).is_none());
}

#[test]
fn single_curve_annotation_projects_parameterized_offset() {
    let stream = "f3d:Design/BulkStream.dat";
    let sketch = SketchId::mint("generated:test:sketch#offset").unwrap();
    let source_curve_id = format!("{stream}:sketch-curve#10");
    let result_curve_id = format!("{stream}:sketch-curve#11");
    let curve = |id: String, record_index, primary_id, secondary_id| SketchCurveIdentity {
        id,
        record_index,
        owner_reference: Some(100),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "262".to_owned(),
        )
        .unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(primary_id).unwrap(),
        secondary_id,
        geometry: None,
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    };
    let source_curve = curve(source_curve_id.clone(), 10, 20, 0);
    let result_curve = curve(result_curve_id.clone(), 11, 21, 7);
    let entity = |id: &str, native_ref: String, start, end| {
        SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            sketch.clone(),
            SketchGeometry::line(start, end).unwrap(),
        )
        .with_native_ref(Some(native_ref))
    };
    let source = entity(
        "synthetic:test:id#source",
        source_curve_id,
        Point2::new(0.0, 0.0),
        Point2::new(10.0, 0.0),
    );
    let result = entity(
        "synthetic:test:id#result",
        result_curve_id,
        Point2::new(0.0, -2.0),
        Point2::new(10.0, -2.0),
    );
    let parameter_of = |expression: &str, evaluated_value| {
        cadmpeg_f3d_native::records::parameters::DesignParameter::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterDraft {
            id: format!("{stream}:design-parameter#12"),
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("305".to_owned())
                .unwrap(),
            record_index: 12,
            source_ordinal: 0,
            source: cadmpeg_f3d_native::records::parameters::DesignParameterSource::new(
                "Linear Dimension-2".into(),
                Some(13),
                Some(cadmpeg_f3d_native::records::identity::Located {
                    value: cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator::Code6,
                    offset: 22,
                }),
            )
            .unwrap(),
            expression: expression.into(),
            expression_offset: 40,
            source_kind_offset: 60,

            unit: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                value: "mm".into(),
                offset: 70,
            }),
            name: "d1".into(),
            name_offset: 80,
            evaluated_value,
            evaluated_value_offset: 90,
        },
    )
    .unwrap()
    };
    let parameter = parameter_of("2 mm", 0.2);
    let frame = DesignDimensionAnnotationFrame::try_new(
        cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrameDraft {
            id: format!("{stream}:design-dimension-annotation-frame#14"),
            companion_record_index: Some(15),
            governing_companion_record_index: 15,
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "256".to_owned(),
            )
            .unwrap(),
            record_index: 14,
            frame_length: 100,
            operands: vec![
                DesignDimensionAnnotationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(0),
                    geometry_reference_offset: 25,
                    role: 3,
                    role_offset: 35,
                },
                DesignDimensionAnnotationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(10),
                    geometry_reference_offset: 40,
                    role: 2,
                    role_offset: 50,
                },
            ],
            entity_genesis: Some(0x80),
            metadata_absent: false,
            annotation_bytes: Vec::new(),
            annotation_byte_offset: 111,
            governing_owner_record_index: 13,
            governing_owner_reference_offset: 112,
            return_members: vec![cadmpeg_f3d_native::records::identity::Located {
                value: std::num::NonZeroU32::new(10).unwrap(),
                offset: 127,
            }],
            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "256".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 100,
            owner_reference: 100,
            owner_reference_offset: 120,
        },
    )
    .unwrap();
    let parameter_id =
        ParameterId::mint("generated:test:parameter#offset").expect("identity grammar");
    let projected = HashMap::from([((stream, 10), &source), ((stream, 11), &result)]);

    let definition = crate::design::dimensions::annotation_offset_dimension_definition(
        &frame,
        super::driving(&parameter, &parameter_id),
        stream,
        &[source_curve.clone(), result_curve.clone()],
        &projected,
        1.0e-6,
        false,
    )
    .expect("single-curve annotation offset");
    assert!(matches!(
        definition,
        SketchConstraintDefinition::Offset {
            pairs,
            distance,
            parameter: Some(crate::design::sketches::OffsetParameter {
                id: actual_parameter,
                negated: false,
            }),
        } if pairs.as_slice() == [crate::design::sketches::SketchOffsetPair {
            source: source.id().clone(),
            result: result.id().clone(),
            source_reversed: true,
        }] && (distance.get() - 2.0).abs() <= 1.0e-9
            && actual_parameter == parameter_id
    ));

    let explicit_frame = DesignDimensionAnnotationFrame::try_new(
        cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrameDraft {
            operands: vec![
                DesignDimensionAnnotationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(0),
                    geometry_reference_offset: 25,
                    role: 3,
                    role_offset: 35,
                },
                DesignDimensionAnnotationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(11),
                    geometry_reference_offset: 40,
                    role: 1,
                    role_offset: 50,
                },
                DesignDimensionAnnotationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(10),
                    geometry_reference_offset: 55,
                    role: 2,
                    role_offset: 65,
                },
            ],
            return_members: vec![
                cadmpeg_f3d_native::records::identity::Located {
                    value: std::num::NonZeroU32::new(10).unwrap(),
                    offset: 142,
                },
                cadmpeg_f3d_native::records::identity::Located {
                    value: std::num::NonZeroU32::new(11).unwrap(),
                    offset: 153,
                },
            ],
            annotation_byte_offset: 126,
            governing_owner_reference_offset: 127,
            ..frame.clone().into_draft()
        },
    )
    .unwrap();
    let explicit_definition = crate::design::dimensions::annotation_offset_dimension_definition(
        &explicit_frame,
        super::driving(&parameter, &parameter_id),
        stream,
        &[source_curve.clone(), result_curve.clone()],
        &projected,
        1.0e-6,
        false,
    )
    .expect("explicit two-curve annotation offset");
    assert!(matches!(
        explicit_definition,
        SketchConstraintDefinition::Offset {
            pairs,
            parameter: Some(crate::design::sketches::OffsetParameter {
                id: actual_parameter,
                negated: false,
            }),
            ..
        } if pairs.as_slice() == [crate::design::sketches::SketchOffsetPair {
            source: source.id().clone(),
            result: result.id().clone(),
            source_reversed: true,
        }] && actual_parameter == parameter_id
    ));

    let one_operand_frame = |source_record_index, role| {
        DesignDimensionAnnotationFrame::try_new(
            cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrameDraft {
                operands: vec![DesignDimensionAnnotationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(source_record_index),
                    geometry_reference_offset: 25,
                    role,
                    role_offset: 35,
                }],
                return_members: vec![cadmpeg_f3d_native::records::identity::Located {
                    value: std::num::NonZeroU32::new(source_record_index).unwrap(),
                    offset: 112,
                }],
                annotation_byte_offset: 96,
                governing_owner_reference_offset: 97,
                ..frame.clone().into_draft()
            },
        )
        .unwrap()
    };
    let one_operand_definition = crate::design::dimensions::annotation_offset_dimension_definition(
        &one_operand_frame(10, 6),
        super::driving(&parameter, &parameter_id),
        stream,
        &[source_curve.clone(), result_curve.clone()],
        &projected,
        1.0e-6,
        false,
    )
    .expect("one-operand annotation offset");
    assert!(matches!(
        one_operand_definition,
        SketchConstraintDefinition::Offset {
            pairs,
            distance,
            parameter: Some(crate::design::sketches::OffsetParameter {
                id: actual_parameter,
                negated: false,
            }),
        } if pairs.as_slice() == [crate::design::sketches::SketchOffsetPair {
            source: source.id().clone(),
            result: result.id().clone(),
            source_reversed: true,
        }] && (distance.get() - 2.0).abs() <= 1.0e-9
            && actual_parameter == parameter_id
    ));
    assert!(
        crate::design::dimensions::annotation_offset_dimension_definition(
            &one_operand_frame(11, 6),
            super::driving(&parameter, &parameter_id),
            stream,
            &[source_curve.clone(), result_curve.clone()],
            &projected,
            1.0e-6,
            false,
        )
        .is_none()
    );

    let refused = |frame: &DesignDimensionAnnotationFrame,
                   governed_by_offset_group: bool,
                   curves: &[SketchCurveIdentity],
                   projected: &HashMap<(&str, u32), &SketchEntity>| {
        crate::design::dimensions::annotation_offset_dimension_definition(
            frame,
            super::driving(&parameter, &parameter_id),
            stream,
            curves,
            projected,
            1.0e-6,
            governed_by_offset_group,
        )
        .is_none()
    };
    let pair = [source_curve.clone(), result_curve.clone()];
    assert!(refused(&one_operand_frame(10, 3), false, &pair, &projected));
    assert!(refused(&one_operand_frame(10, 6), true, &pair, &projected));
    assert!(!refused(&frame, true, &pair, &projected));

    let short_source = entity(
        "synthetic:test:id#short-source",
        format!("{stream}:sketch-curve#10"),
        Point2::new(0.0, 0.0),
        Point2::new(2.0, 0.0),
    );
    let projected_short = HashMap::from([((stream, 10), &short_source), ((stream, 11), &result)]);
    assert!(refused(
        &one_operand_frame(10, 6),
        false,
        &pair,
        &projected_short
    ));
    assert!(!refused(&frame, false, &pair, &projected_short));

    let unprojected_curve = curve(format!("{stream}:sketch-curve#12"), 12, 22, 8);
    let with_unprojected = [
        source_curve.clone(),
        result_curve.clone(),
        unprojected_curve.clone(),
    ];
    assert!(refused(
        &one_operand_frame(10, 6),
        false,
        &with_unprojected,
        &projected
    ));

    let opposite = entity(
        "synthetic:test:id#opposite",
        format!("{stream}:sketch-curve#12"),
        Point2::new(0.0, 2.0),
        Point2::new(10.0, 2.0),
    );
    let projected_two_sided = HashMap::from([
        ((stream, 10), &source),
        ((stream, 11), &result),
        ((stream, 12), &opposite),
    ]);
    assert!(refused(
        &one_operand_frame(10, 6),
        false,
        &with_unprojected,
        &projected_two_sided
    ));

    let duplicate_curve_id = format!("{stream}:sketch-curve#12");
    let duplicate_curve = curve(duplicate_curve_id.clone(), 12, 22, 8);
    let duplicate = entity(
        "synthetic:test:id#duplicate",
        duplicate_curve_id,
        Point2::new(2.0, -2.0),
        Point2::new(8.0, -2.0),
    );
    let projected_with_duplicate = HashMap::from([
        ((stream, 10), &source),
        ((stream, 11), &result),
        ((stream, 12), &duplicate),
    ]);
    for frame in [frame.clone(), one_operand_frame(10, 6)] {
        assert!(
            crate::design::dimensions::annotation_offset_dimension_definition(
                &frame,
                super::driving(&parameter, &parameter_id),
                stream,
                &[
                    curve(format!("{stream}:sketch-curve#10"), 10, 20, 0),
                    curve(format!("{stream}:sketch-curve#11"), 11, 21, 7),
                    duplicate_curve.clone(),
                ],
                &projected_with_duplicate,
                1.0e-6,
                false,
            )
            .is_none()
        );
    }

    // A driven dimension measures the value of its frame, not the older literal
    // of its parameter.
    let stale = parameter_of("5 mm", 0.5);
    let measured = super::linear::driven::measured(1, 0.2);
    let added = cadmpeg_core::decode::u64_from_index(measured.len());
    let mut draft = frame.into_draft();
    draft.annotation_bytes = measured;
    draft.governing_owner_reference_offset += added;
    draft.return_members[0].offset += added;
    draft.governing_companion_record_index = 14;
    let driven_frame = DesignDimensionAnnotationFrame::try_new(draft).unwrap();
    let placement = super::linear::offset_placement(stream);
    let owner = cadmpeg_f3d_native::records::parameters::DesignParameterOwner::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
            parameter_record_index: 12,
            companion_record_index: 14,
            ..crate::design::test_support::parameter_owner_wire(stream, 10, 13)
        },
    )
    .unwrap();
    let sketch = crate::record_ids::neutral_sketch_id(&placement);
    let entities = [source, result].map(|mut entity| {
        entity.sketch = sketch.clone();
        entity
    });
    let (constraints, conflicts) = crate::design::dimensions::project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&stale),
            owners: std::slice::from_ref(&owner),
            pairs: &[],
            groups: &[],
            annotation_frames: std::slice::from_ref(&driven_frame),
            null_pairs: &[],
            companions: &[],
            recipe_records: &[],
            points: &[],
            curves: &[source_curve, result_curve],
            entities: &entities,
        },
        &[],
        &[],
        EPS_DIMENSION_PROJECTION_LINEAR,
    );
    assert!(
        constraints.iter().any(|constraint| matches!(
            &constraint.definition,
            SketchConstraintDefinition::Offset { distance, parameter: Some(_), .. }
                if (distance.get() - 2.0).abs() <= 1.0e-9
        )),
        "{constraints:#?}"
    );
    // The frame names one curve, so the search by size finds the result.
    let offset = constraints
        .iter()
        .find(|constraint| {
            matches!(
                constraint.definition,
                SketchConstraintDefinition::Offset { .. }
            )
        })
        .expect("the offset");
    assert!(
        conflicts.found_by_size.contains(offset.id.as_str()),
        "{conflicts:#?}"
    );
}

#[test]
fn mixed_circle_arc_offset_uses_concentric_radius_difference() {
    let circle = SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(20.0).unwrap()).unwrap();
    let arc = SketchGeometry::arc(
        Point2::new(0.0, 0.0),
        Length::new(22.0).unwrap(),
        Angle::new(-0.2).unwrap(),
        Angle::new(0.1).unwrap(),
    )
    .unwrap();
    let distance = crate::design::curve_offset::curve_offset(&circle, &arc, 1.0e-6)
        .expect("concentric circle-to-arc offset");
    assert!((distance + 2.0).abs() <= 1.0e-9);

    let clockwise_arc = SketchGeometry::arc(
        Point2::new(0.0, 0.0),
        Length::new(22.0).unwrap(),
        Angle::new(0.1).unwrap(),
        Angle::new(-0.2).unwrap(),
    )
    .unwrap();
    let distance = crate::design::curve_offset::curve_offset(&clockwise_arc, &circle, 1.0e-6)
        .expect("concentric arc-to-circle offset");
    assert!((distance + 2.0).abs() <= 1.0e-9);

    let displaced_arc = SketchGeometry::arc(
        Point2::new(1.0e-6, 0.0),
        Length::new(22.0).unwrap(),
        Angle::new(0.1).unwrap(),
        Angle::new(-0.2).unwrap(),
    )
    .unwrap();
    assert!(crate::design::curve_offset::curve_offset(&circle, &displaced_arc, 1.0e-6).is_none());
}

#[test]
fn angular_point_operand_selects_unique_incident_line_by_value() {
    let point = sketch_entity(
        "generated:test:point#vertex",
        SketchGeometry::point(Point2::new(0.0, 0.0)).unwrap(),
    );
    let explicit = sketch_entity(
        "generated:test:line#explicit",
        SketchGeometry::line(Point2::new(2.0, -2.0), Point2::new(2.0, 2.0)).unwrap(),
    );
    let diagonal = sketch_entity(
        "generated:test:line#diagonal",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(2.0, 2.0)).unwrap(),
    );
    let horizontal = sketch_entity(
        "generated:test:line#horizontal",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(2.0, 0.0)).unwrap(),
    );
    let projected = HashMap::from([
        (("native", 1), &point),
        (("native", 2), &explicit),
        (("native", 3), &diagonal),
        (("native", 4), &horizontal),
    ]);

    let lines = indirect_angular_lines(
        "native",
        &[&point, &explicit],
        std::f64::consts::FRAC_PI_4,
        &projected,
        0.0,
    )
    .unwrap();
    // Two lines meet the point, so the angle chose the diagonal one.
    assert_eq!(
        lines,
        ((diagonal.id().clone(), explicit.id().clone()), true)
    );
    let supplementary = indirect_angular_lines(
        "native",
        &[&point, &explicit],
        3.0 * std::f64::consts::FRAC_PI_4,
        &projected,
        0.0,
    )
    .unwrap();
    assert_eq!(supplementary, lines);
    let duplicate_diagonal = sketch_entity(
        "generated:test:line#duplicate-diagonal",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(4.0, 4.0)).unwrap(),
    );
    let projected_with_duplicate = HashMap::from([
        (("native", 1), &point),
        (("native", 2), &explicit),
        (("native", 3), &diagonal),
        (("native", 4), &horizontal),
        (("native", 5), &duplicate_diagonal),
    ]);
    assert!(indirect_angular_lines(
        "native",
        &[&point, &explicit],
        std::f64::consts::FRAC_PI_4,
        &projected_with_duplicate,
        0.0
    )
    .is_none());
}

fn counted_group(
    (source_kind, unit, value): (&str, &str, f64),
    position: Point2,
    owner_role: u32,
) -> (
    [SketchEntityId; 3],
    Vec<crate::design::sketches::SketchConstraint>,
) {
    let stream = "f3d:A";
    let placement = DesignSketchPlacement {
        display_name: None,
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            0,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .unwrap(),

        id: format!("{stream}:design-sketch-placement#0"),
        scope_record_index: Some(10),
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "0_100".to_owned(),
        )
        .expect("valid entity ID"),

        visibility: None,

        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "356".to_owned(),
        )
        .unwrap(),
        record_index: 11,

        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "259".to_owned(),
        )
        .unwrap(),
    };
    let parameter = crate::design::test_support::dimension_parameter(
        (4, source_kind),
        &format!("{value} {unit}"),
        "d4",
        (value, unit),
    );
    let owner = cadmpeg_f3d_native::records::parameters::DesignParameterOwner::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
            id: format!("{stream}:design-parameter-owner#21"),
            byte_offset: 0,
            frame_length: 104,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "292".to_owned(),
            )
            .unwrap(),
            record_index: 21,
            scope_record_index: 10,
            local_ordinal: 0,
            evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(value).unwrap(),
            evaluated_value_offset: 40,
            parameter_record_index: 20,
            owned_ordinal: 0,
            variant: Some(0),
            companion_record_index: 22,
        },
    )
    .unwrap();
    let companion = DesignParameterCompanion::unbound(
        format!("{stream}:design-parameter-companion#22"),
        0,
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("408".to_owned())
            .unwrap(),
        22,
        21,
        std::num::NonZeroU64::new(1).unwrap(),
        42,
    )
    .bound(cadmpeg_f3d_native::records::parameters::DesignCompanionPayload::new(58, 0, Vec::new()));
    let group = DesignDimensionLocusGroup {
        id: format!("{stream}:design-dimension-locus-group#30"),
        companion_record_index: 22,
        byte_offset: 0,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "277".to_owned(),
        )
        .unwrap(),
        record_index: 30,
        frame_length: 100,
        loci: vec![
            DesignDimensionLocus {
                returned: cadmpeg_f3d_native::records::identity::Located {
                    value: 40,
                    offset: 0,
                },
                geometry_record_index: 40,
                geometry_reference_offset: 0,
                role: 0,
                role_offset: 0,
            },
            DesignDimensionLocus {
                returned: cadmpeg_f3d_native::records::identity::Located {
                    value: 41,
                    offset: 0,
                },
                geometry_record_index: 41,
                geometry_reference_offset: 0,
                role: 0,
                role_offset: 0,
            },
        ],
        owner_reference: 100,
        owner_reference_offset: 0,
        owner_role,
        owner_role_offset: 0,
        state: 0,
        state_offset: 0,
        next_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "273".to_owned(),
        )
        .unwrap(),
        next_record_index: 31,
        next_byte_offset: 100,
    };
    let point = SketchPoint::try_from(cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
        id: format!("{stream}:sketch-point#40"),
        record_index: 40,
        owner_reference: Some(100),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("300".to_owned()).unwrap(),
        byte_offset: 0,
        coordinate_offset: 0,
        companion: cadmpeg_f3d_native::records::sketch_geometry::SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::version11(
            std::num::NonZeroU64::new(40).unwrap(),
            cadmpeg_f3d_native::records::sketch_geometry::SketchPointClosure::Selector0State0,
            None,
            0.0,
        ),
        paired_reference: 0,
        coordinates: position,
    })
    .unwrap();
    let curve = |record_index: u32, start: Point2, end: Point2| {
        let delta_u = end.u - start.u;
        let delta_v = end.v - start.v;
        let length = delta_u.hypot(delta_v);
        SketchCurveIdentity {
            id: format!("{stream}:sketch-curve#{record_index}"),
            record_index,
            owner_reference: Some(100),
            geometry_group: None,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "301".to_owned(),
            )
            .unwrap(),
            byte_offset: 0,
            geometry_offset: 0,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
            secondary_id: 0,
            geometry: Some(
                SketchCurveGeometry::line(
                    Point3::new(start.u, start.v, 0.0),
                    Point3::new(end.u, end.v, 0.0),
                    Vector3::new(delta_u / length, delta_v / length, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            ),
            planar_z_noise: None,
            tail_marker: None,
            construction: None,
            fixed: None,
        }
    };
    let explicit = curve(41, Point2::new(0.0, 0.0), Point2::new(2.0, 0.0));
    let candidate = curve(42, Point2::new(0.0, 0.0), Point2::new(1.0, 3.0f64.sqrt()));
    let sketch = neutral_sketch_id(&placement);
    let point_entity = SketchEntity::new(
        SketchEntityId::mint("generated:test:point#40").unwrap(),
        sketch.clone(),
        SketchGeometry::point(point.coordinates()).unwrap(),
    )
    .with_native_ref(Some(point.id.clone()));
    let explicit_entity = SketchEntity::new(
        SketchEntityId::mint("generated:test:line#41").unwrap(),
        sketch.clone(),
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(2.0, 0.0)).unwrap(),
    )
    .with_native_ref(Some(explicit.id.clone()));
    let candidate_entity = SketchEntity::new(
        SketchEntityId::mint("generated:test:line#42").unwrap(),
        sketch.clone(),
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(1.0, 3.0f64.sqrt())).unwrap(),
    )
    .with_native_ref(Some(candidate.id.clone()));
    let entities = vec![point_entity, explicit_entity, candidate_entity];
    let curves = vec![explicit, candidate];
    let constraints = project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&parameter),
            owners: std::slice::from_ref(&owner),
            pairs: &[],
            groups: std::slice::from_ref(&group),
            annotation_frames: &[],
            null_pairs: &[],
            companions: std::slice::from_ref(&companion),
            recipe_records: &[],
            points: std::slice::from_ref(&point),
            curves: &curves,
            entities: &entities,
        },
        &[],
    );
    let ids = [0, 1, 2].map(|at: usize| entities[at].id().clone());
    (ids, constraints)
}

#[test]
fn counted_angular_group_projects_unique_point_selected_line() {
    let dimension = ("Angular Dimension-4", "rad", std::f64::consts::FRAC_PI_3);
    let ([_, explicit, candidate], constraints) =
        counted_group(dimension, Point2::new(0.0, 0.0), 1);
    assert_eq!(constraints.len(), 1);
    assert!(matches!(
        &constraints[0].definition,
        SketchConstraintDefinition::Angle {
            first,
            second,
            sweep: None,
            parameter: actual_parameter,
        } if first == &candidate
            && second == &explicit
            && actual_parameter == &neutral_parameter_id_parts("f3d:A", 20)
    ));
}

#[test]
fn a_counted_group_with_an_owner_role_states_the_relation_of_the_role() {
    let dimension = ("Linear Dimension-4", "mm", 0.3175);
    let ([point, line, _], constraints) = counted_group(dimension, Point2::new(-3.0, 0.0), 1);
    let [constraint] = constraints.as_slice() else {
        panic!("one constraint: {constraints:#?}");
    };
    assert_eq!(
        constraint.definition,
        SketchConstraintDefinition::Coincident {
            entities: vec![point, line],
        }
    );
}

#[test]
fn a_counted_group_without_an_owner_role_states_the_distance_that_its_members_have() {
    let dimension = ("Linear Dimension-4", "mm", 0.4);
    let ([point, line, _], constraints) = counted_group(dimension, Point2::new(-3.0, 4.0), 0);
    let [constraint] = constraints.as_slice() else {
        panic!("one constraint: {constraints:#?}");
    };
    assert_eq!(
        constraint.definition,
        SketchConstraintDefinition::Distance {
            entities: vec![point, line],
            parameter: neutral_parameter_id_parts("f3d:A", 20),
        }
    );
    let (_, constraints) = counted_group(dimension, Point2::new(-3.0, 5.0), 0);
    assert!(constraints.iter().all(|constraint| matches!(
        constraint.definition,
        SketchConstraintDefinition::Native { .. }
    )));
}

#[test]
fn parallel_group_binds_one_common_axis_angle() {
    let line = |id: &str, end: Point2| {
        SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            SketchId::mint("generated:test:sketch#0").unwrap(),
            SketchGeometry::line(Point2::new(0.0, 0.0), end).unwrap(),
        )
    };
    let first = line("generated:test:line#first", Point2::new(1.0, 1.0));
    let second = line("generated:test:line#second", Point2::new(-2.0, -2.0));
    let mismatch = line("generated:test:line#mismatch", Point2::new(1.0, 0.0));
    let crossed = line("generated:test:line#crossed", Point2::new(1.0, -1.0));
    let dimension = |source_kind: &str| {
        parse_design_parameter_record(&parameter_record(
            Some(44),
            "45 deg",
            source_kind,
            Some("deg"),
            "d1",
            std::f64::consts::FRAC_PI_4,
        ))
        .expect("generated angular dimension is canonical")
    };
    let parameter = dimension("Angular Dimension-2");
    let parameter_id =
        ParameterId::mint("generated:test:parameter#axis-angle").expect("identity grammar");
    for (source_kind, admitted) in [
        ("Angular Dimension-3", true),
        ("Angular Dimension-17", true),
        ("Angular Dimension", true),
        ("Linear Dimension-2", false),
        ("Angular Dimension-2a", false),
    ] {
        let candidate = dimension(source_kind);
        assert_eq!(
            crate::design::dimensions::parallel_group_axis_angle_definition(
                &[&first, &second],
                &candidate,
                candidate.evaluated_value().get(),
                &parameter_id,
                0.0
            )
            .is_some(),
            admitted,
            "{source_kind}"
        );
    }

    assert!(matches!(
        crate::design::dimensions::parallel_group_axis_angle_definition(
            &[&first, &second],
            &parameter,
            parameter.evaluated_value().get(),
            &parameter_id, 0.0),
        Some(SketchConstraintDefinition::AngleToAxis {
            entity,
            axis: SketchAxis::Horizontal,
            parameter,
        }) if entity == first.id().clone() && parameter == parameter_id
    ));
    assert!(
        crate::design::dimensions::parallel_group_axis_angle_definition(
            &[&first, &mismatch],
            &parameter,
            parameter.evaluated_value().get(),
            &parameter_id,
            0.0
        )
        .is_none()
    );
    assert!(
        crate::design::dimensions::parallel_group_axis_angle_definition(
            &[&first, &crossed],
            &parameter,
            parameter.evaluated_value().get(),
            &parameter_id,
            0.0
        )
        .is_none()
    );
}

#[test]
fn counted_horizontal_line_respects_document_linear_tolerance() {
    let line = sketch_entity(
        "generated:test:line#horiz-tol",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 1.0e-5)).unwrap(),
    );
    assert!(matches!(
        crate::design::dimensions::counted_role_relation_at_tolerance(
            &[&line],
            &[SketchConstraintKind::Horizontal],
            1.0e-4,
        ),
        Some(SketchConstraintDefinition::Horizontal { .. })
    ));
}

#[test]
fn atomic_midpoint_and_symmetry_respect_document_linear_tolerance() {
    let line = sketch_entity(
        "generated:test:line#mid",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).unwrap(),
    );
    let point = sketch_entity(
        "generated:test:point#mid",
        SketchGeometry::point(Point2::new(5.000_01, 0.0)).unwrap(),
    );
    assert!(matches!(
        exact_atomic_constraint(SketchConstraintKind::Midpoint, &[&line, &point], 1.0e-4),
        Some(SketchConstraintDefinition::Midpoint { .. })
    ));

    let left = sketch_entity(
        "generated:test:point#sym-l",
        SketchGeometry::point(Point2::new(-2.0, 3.0)).unwrap(),
    );
    let axis = sketch_entity(
        "generated:test:line#sym-axis",
        SketchGeometry::line(Point2::new(0.0, -5.0), Point2::new(0.0, 5.0)).unwrap(),
    );
    let right = sketch_entity(
        "generated:test:point#sym-r",
        SketchGeometry::point(Point2::new(2.000_01, 3.0)).unwrap(),
    );
    assert!(matches!(
        exact_atomic_constraint(
            SketchConstraintKind::Symmetry,
            &[&left, &axis, &right],
            1.0e-4
        ),
        Some(SketchConstraintDefinition::Symmetric { .. })
    ));
}

#[test]
fn coincident_loci_meet_within_the_tolerance_of_the_document() {
    let line = sketch_entity(
        "generated:test:line#0",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).unwrap(),
    );
    let point = sketch_entity(
        "generated:test:point#0",
        SketchGeometry::point(Point2::new(10.0 + 1.0e-7, 0.0)).unwrap(),
    );
    let loci = crate::test_support::with_decode_context(|decode_ctx| {
        crate::design::dimensions::exact_coincident_loci(&[&line, &point], 1.0e-5, decode_ctx)
    })
    .unwrap();
    assert!(loci.is_some(), "{loci:?}");
}

#[test]
fn a_presentation_frame_angle_holds_within_the_tolerance_of_the_document() {
    let stream = "f3d:A";
    let turned = std::f64::consts::FRAC_PI_2 + 5.0e-7;
    let first = sketch_entity(
        "generated:test:line#first",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).unwrap(),
    );
    let second = sketch_entity(
        "generated:test:line#second",
        SketchGeometry::line(
            Point2::new(0.0, 0.0),
            Point2::new(10.0 * turned.cos(), 10.0 * turned.sin()),
        )
        .unwrap(),
    );
    let parameter = parse_design_parameter_record(&parameter_record(
        Some(46),
        "90 deg",
        "Angular Dimension-1",
        Some("deg"),
        "d1",
        std::f64::consts::FRAC_PI_2,
    ))
    .expect("synthetic angular dimension");
    let projected = HashMap::from([((stream, 1), &first), ((stream, 2), &second)]);
    let definition = crate::design::dimensions::presentation_dimension_definition(
        stream,
        &super::presentation_frame(
            format!("{stream}:design-dimension-presentation-frame#1"),
            [1, 2],
        ),
        &projected,
        super::driving(
            &parameter,
            &ParameterId::mint("synthetic:test:id#parameter:d1").expect("identity grammar"),
        ),
        1.0e-5,
    );
    assert!(
        matches!(definition, Some(SketchConstraintDefinition::Angle { .. })),
        "{definition:?}"
    );
}

#[test]
fn a_point_within_the_tolerance_of_a_curve_of_a_group_lies_on_it() {
    // The state names a relation of one line, so the pair is read by its geometry.
    const HORIZONTAL_STATE: u32 = 0x40;
    let line = sketch_entity(
        "generated:test:line#0",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).unwrap(),
    );
    let point = sketch_entity(
        "generated:test:point#0",
        SketchGeometry::point(Point2::new(5.0, 5.0e-6)).unwrap(),
    );
    let definition = crate::design::dimensions::state_zero_group_relation(
        &[&point, &line],
        HORIZONTAL_STATE,
        1.0e-5,
    );
    assert!(
        matches!(
            definition,
            Some(SketchConstraintDefinition::Coincident { .. })
        ),
        "{definition:?}"
    );
}
