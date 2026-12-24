// SPDX-License-Identifier: Apache-2.0
use crate::decode::section::relation::{LocusPair, SameCoordinate, SectionRelation};
use crate::decode::section::test_support;
use crate::decode::section::{SectionEntity, SectionFrame};
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::units::{UnitVector2, UnitVector3};

use super::*;
use crate::decode::sketch::axis::SectionAxis;
use cadmpeg_ir::design::ids::SketchConstraintId;
use cadmpeg_ir::design::ops::sketch::{
    Contact, DefiningRole, DistanceAxis, RadialMeasure, SketchRelation,
};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::design::units::Quantity;

const RECORD: &str = "creo:featdefs:sketch#917";

fn curve(key: &str, geometry: SectionGeometry, endpoints: &[u32]) -> SectionEntity {
    SectionEntity {
        endpoint_refs: endpoints
            .iter()
            .map(|point| format!("{RECORD}:point#{point}"))
            .collect(),
        ..test_support::entity(&id(key), geometry)
    }
}

fn id(key: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("creo:model:sketch_entity#917:{key}")).expect("entity id")
}

fn minted(point: u32) -> SketchEntityId {
    SketchEntityId::mint(format!("creo:model:sketch_point#917/{point}")).expect("point id")
}

fn parameter(key: &str) -> ParameterId {
    ParameterId::mint(format!("creo:featdefs:parameter#917:{key}")).expect("parameter id")
}

fn length(value: f64) -> Length {
    Length::new(value).expect("finite length")
}

fn section_of(curves: Vec<SectionEntity>) -> Section {
    Section {
        native_ref: Some(RECORD.to_owned()),
        ..test_support::section(
            &SketchId::mint("creo:model:sketch#917").expect("sketch id"),
            curves,
            Vec::new(),
        )
    }
}

/// A line from (0, 0) to (10, 0), a quarter arc about (10, 5) from (10, 0)
/// to (15, 5), and the point record that both share.
fn section() -> Section {
    section_of(vec![
        curve(
            "line",
            SectionGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).expect("line"),
            &[1, 2],
        ),
        curve(
            "arc",
            SectionGeometry::arc(
                Point2::new(10.0, 5.0),
                length(5.0),
                Angle::new(-std::f64::consts::FRAC_PI_2).expect("angle"),
                Angle::new(0.0).expect("angle"),
            )
            .expect("arc"),
            &[2, 3],
        ),
        curve(
            "joint",
            SectionGeometry::point(Point2::new(10.0, 0.0)).expect("point"),
            &[2],
        ),
    ])
}

fn section_points() -> Points {
    Points::new(&section()).expect("points")
}

fn kinds() -> BTreeMap<ParameterId, ValueKind> {
    BTreeMap::from([
        (parameter("length"), ValueKind::Quantity(Quantity::LENGTH)),
        (parameter("angle"), ValueKind::Quantity(Quantity::ANGLE)),
    ])
}

#[test]
fn a_shared_point_record_is_one_point_entity_with_a_role_per_curve() {
    let mut points = section_points();
    let joint = id("joint");
    assert_eq!(points.at(&id("line"), CurvePoint::End), Some(joint.clone()));
    assert_eq!(
        points.at(&id("arc"), CurvePoint::Start),
        Some(joint.clone())
    );
    assert_eq!(
        points.roles[&joint],
        [
            EntityRole {
                of: id("line"),
                role: DefiningRole::End
            },
            EntityRole {
                of: id("arc"),
                role: DefiningRole::Start
            },
        ]
    );
    let start = points
        .at(&id("line"), CurvePoint::Start)
        .expect("minted start");
    assert_eq!(start.as_str(), "creo:model:sketch_point#917/1");
    assert_eq!(
        Points::position(&points, &start),
        FinitePoint2::new(Point2 { u: 0.0, v: 0.0 })
    );
    let end = points.at(&id("arc"), CurvePoint::End).expect("arc end");
    let at = Points::position(&points, &end).expect("arc end position");
    assert!((at.get().u - 15.0).abs() < 1e-12 && (at.get().v - 5.0).abs() < 1e-12);
}

#[test]
fn a_centre_is_minted_once_with_its_role() {
    let mut points = section_points();
    let center = points.at(&id("arc"), CurvePoint::Center).expect("centre");
    assert_eq!(
        points.at(&id("arc"), CurvePoint::Center),
        Some(center.clone())
    );
    assert_eq!(
        points.roles[&center],
        [EntityRole {
            of: id("arc"),
            role: DefiningRole::Center
        }]
    );
    assert_eq!(points.at(&id("line"), CurvePoint::Center), None);
}

#[test]
fn geometric_relations_keep_their_meaning() {
    assert_eq!(
        relation_of(&SectionRelationKind::Horizontal { entity: id("line") }),
        SketchRelation::Horizontal {
            a: Operand::Entity(id("line")),
            b: None
        }
    );
    assert_eq!(
        relation_of(&SectionRelationKind::TangentLoci {
            first: SketchLocus::End(id("line")),
            second: SketchLocus::Start(id("arc")),
        }),
        SketchRelation::Tangent {
            a: Operand::Entity(id("line")),
            b: Operand::Entity(id("arc")),
            contact: Some(Contact::Ends([id("joint"), id("joint")])),
        }
    );
    assert_eq!(
        relation_of(&SectionRelationKind::SameCoordinate {
            relation: SameCoordinate::try_new(
                SketchLocus::Start(id("line")),
                SketchLocus::End(id("line")),
                SectionAxis::V,
            )
            .expect("distinct loci"),
        }),
        SketchRelation::Horizontal {
            a: Operand::Entity(minted(1)),
            b: Some(Operand::Entity(id("joint"))),
        }
    );
}

fn stated(kind: &SectionRelationKind) -> Stated {
    relation(kind, &mut section_points(), &kinds()).expect("relation")
}

fn relation_of(kind: &SectionRelationKind) -> SketchRelation<Planar> {
    match stated(kind).statement {
        Statement::Relations(relation, further) if further.is_empty() => relation,
        statement => panic!("one relation: {statement:#?}"),
    }
}

#[test]
fn dimensions_bind_parameters_of_their_quantity() {
    assert_eq!(
        relation_of(&SectionRelationKind::DistanceLoci {
            first: SketchLocus::Start(id("line")),
            second: SketchLocus::End(id("arc")),
            parameter: parameter("length"),
        }),
        SketchRelation::Distance {
            a: Operand::Entity(minted(1)),
            b: Operand::Entity(minted(3)),
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            value: Dimension::Parameter(parameter("length")),
        }
    );
    assert_eq!(
        relation_of(&SectionRelationKind::Diameter {
            entity: id("arc"),
            parameter: parameter("length"),
        }),
        SketchRelation::Radial {
            of: id("arc"),
            measure: RadialMeasure::Diameter,
            value: Dimension::Parameter(parameter("length")),
        }
    );
    let SketchRelation::Native { kind, values, .. } = relation_of(&SectionRelationKind::Radius {
        entity: id("arc"),
        parameter: parameter("angle"),
    }) else {
        panic!("a radius bound to an angle is no radial dimension");
    };
    assert_eq!(kind.as_str(), "creo:radius");
    assert_eq!(
        values,
        [ScalarDimension::Angle(Dimension::Parameter(parameter(
            "angle"
        )))]
    );
}

#[test]
fn a_horizontal_distance_runs_from_the_lesser_coordinate() {
    let SketchRelation::Distance { a, b, along, .. } =
        relation_of(&SectionRelationKind::HorizontalDistance {
            first: SketchLocus::End(id("arc")),
            second: SketchLocus::Start(id("line")),
            parameter: parameter("length"),
        })
    else {
        panic!("a horizontal distance");
    };
    assert_eq!(along, Some(DistanceAxis::Horizontal));
    assert_eq!(a, Operand::Entity(minted(1)));
    assert_eq!(b, Operand::Entity(minted(3)));
}

#[test]
fn a_relation_with_no_relation_of_the_vocabulary_stays_native() {
    assert_eq!(
        relation_of(&SectionRelationKind::PointCoordinateValues {
            point: SketchLocus::Start(id("line")),
            values: [length(1.0), length(2.0)],
        }),
        SketchRelation::Native {
            kind: NonBlankString::new("creo:point_coordinate_values").expect("kind"),
            operands: vec![Operand::Entity(minted(1))],
            values: vec![
                ScalarDimension::Length(Dimension::Literal(length(1.0))),
                ScalarDimension::Length(Dimension::Literal(length(2.0))),
            ],
        }
    );
    let difference = Angle::new(0.5).expect("angle");
    assert_eq!(
        relation_of(&SectionRelationKind::AngleDifference {
            first: 1,
            second: 2,
            difference: 3,
            value: difference,
        }),
        SketchRelation::Native {
            kind: NonBlankString::new("creo:angle_difference").expect("kind"),
            operands: Vec::new(),
            values: vec![ScalarDimension::Angle(Dimension::Literal(difference))],
        }
    );
}

#[test]
fn a_direction_row_over_a_point_stays_native() {
    for (kind, name) in [
        (
            SectionRelationKind::Horizontal {
                entity: id("joint"),
            },
            "creo:horizontal",
        ),
        (
            SectionRelationKind::Vertical {
                entity: id("joint"),
            },
            "creo:vertical",
        ),
    ] {
        assert_eq!(
            relation_of(&kind),
            SketchRelation::Native {
                kind: NonBlankString::new(name).expect("kind"),
                operands: vec![Operand::Entity(id("joint"))],
                values: Vec::new(),
            }
        );
    }
}

#[test]
fn a_native_relation_states_the_curve_of_a_point_that_the_curve_does_not_have() {
    let row = stated(&SectionRelationKind::EqualDistance {
        first: LocusPair {
            first: SketchLocus::Start(id("line")),
            second: SketchLocus::End(id("line")),
        },
        second: LocusPair {
            first: SketchLocus::Center(id("line")),
            second: SketchLocus::End(id("arc")),
        },
    });
    assert!(row.unplaced);
    assert_eq!(
        row.statement,
        Statement::Relations(
            SketchRelation::Native {
                kind: NonBlankString::new("creo:equal_distance").expect("kind"),
                operands: vec![
                    Operand::Entity(minted(1)),
                    Operand::Entity(id("joint")),
                    Operand::Entity(id("line")),
                    Operand::Entity(minted(3)),
                ],
                values: Vec::new(),
            },
            Vec::new()
        )
    );
}

#[test]
fn a_relation_on_the_start_of_a_line_without_endpoint_records_names_a_point_there() {
    let mut points = Points::new(&section_of(vec![
        curve(
            "saved",
            SectionGeometry::line(Point2::new(2.0, 3.0), Point2::new(9.0, 3.0)).expect("line"),
            &[],
        ),
        curve(
            "point",
            SectionGeometry::point(Point2::new(2.0, 7.0)).expect("point"),
            &[2],
        ),
    ]))
    .expect("points");
    let row = relation(
        &SectionRelationKind::SameCoordinate {
            relation: SameCoordinate::try_new(
                SketchLocus::Start(id("saved")),
                SketchLocus::Entity(id("point")),
                SectionAxis::U,
            )
            .expect("distinct loci"),
        },
        &mut points,
        &kinds(),
    )
    .expect("relation");
    let start = SketchEntityId::mint("creo:model:sketch_end#917:saved:start").expect("point id");
    assert!(!row.unplaced);
    assert_eq!(
        row.statement,
        Statement::Relations(
            SketchRelation::Vertical {
                a: Operand::Entity(start.clone()),
                b: Some(Operand::Entity(id("point"))),
            },
            Vec::new()
        )
    );
    assert_eq!(
        Points::position(&points, &start),
        FinitePoint2::new(Point2 { u: 2.0, v: 3.0 })
    );
}

#[test]
fn a_parameter_without_a_quantity_is_not_stated_as_a_plain_number() {
    let unread = stated(&SectionRelationKind::Native {
        native_kind: cadmpeg_core::nonblank_literal!("creo:relation:24"),
        entities: vec![id("line")],
        parameter: Some(parameter("unread")),
        indexed: false,
    });
    assert!(unread.unread);
    assert_eq!(
        unread.statement,
        Statement::Relations(
            SketchRelation::Native {
                kind: NonBlankString::new("creo:relation:24").expect("kind"),
                operands: vec![Operand::Entity(id("line"))],
                values: Vec::new(),
            },
            Vec::new()
        )
    );
    assert_eq!(
        relation_of(&SectionRelationKind::Radius {
            entity: id("arc"),
            parameter: parameter("unread"),
        }),
        SketchRelation::Radial {
            of: id("arc"),
            measure: RadialMeasure::Radius,
            value: Dimension::Parameter(parameter("unread")),
        }
    );
}

#[test]
fn a_coincidence_of_one_point_with_itself_states_no_relation() {
    let row = stated(&SectionRelationKind::CoincidentLoci {
        loci: [SketchLocus::End(id("line")), SketchLocus::Start(id("arc"))],
    });
    assert_eq!(row.statement, Statement::OnePoint);
}

#[test]
fn a_loss_names_each_relation_that_the_design_states_with_less() {
    let mut section = section();
    let rows = [
        SectionRelationKind::CoincidentLoci {
            loci: [SketchLocus::End(id("line")), SketchLocus::Start(id("arc"))],
        },
        SectionRelationKind::EqualDistance {
            first: LocusPair {
                first: SketchLocus::Start(id("line")),
                second: SketchLocus::End(id("line")),
            },
            second: LocusPair {
                first: SketchLocus::Center(id("line")),
                second: SketchLocus::End(id("arc")),
            },
        },
        SectionRelationKind::Native {
            native_kind: cadmpeg_core::nonblank_literal!("creo:relation:24"),
            entities: vec![id("line")],
            parameter: Some(parameter("unread")),
            indexed: false,
        },
    ];
    section.relations = (1..)
        .zip(rows)
        .map(|(row, kind)| SectionRelation {
            id: SketchConstraintId::mint(format!("creo:model:sketch_constraint#917:{row}"))
                .expect("constraint id"),
            kind,
            active: None,
        })
        .collect();
    let sections = [section];
    let scan = crate::test_support::empty_container_scan();
    let owners = Owners::new(&scan, &[], &sections).expect("owners");
    let names = Names::new(&scan, []);
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        project(ctx, &sections, &[], &owners, &names, &mut ir, &mut losses)
    })
    .expect("sketches");
    let named = losses
        .iter()
        .map(|loss| {
            let row = loss.message.rsplit(": ").next().expect("relation");
            (loss.code.clone(), row)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        named,
        [
            (
                CreoLossCode::SectionRelationSinglePoint.kind(),
                "creo:model:sketch_constraint#917:1"
            ),
            (
                CreoLossCode::SectionRelationLocusUnplaced.kind(),
                "creo:model:sketch_constraint#917:2"
            ),
            (
                CreoLossCode::SectionRelationValueUnread.kind(),
                "creo:model:sketch_constraint#917:3"
            ),
        ]
    );
    let stated = ir.design.sketch_constraints.iter();
    assert_eq!(
        stated.map(|row| row.id.as_str()).collect::<Vec<_>>(),
        [
            "creo:model:sketch_constraint#917:2",
            "creo:model:sketch_constraint#917:3"
        ]
    );
}

#[test]
fn a_stored_frame_is_the_resolved_plane_and_an_unread_one_states_none() {
    let owner = FeatureId::mint("creo:model:sketch_feature#917").expect("owner");
    let placed = Section {
        frame: Some(
            SectionFrame::read(
                cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 2.0),
                Vector3::new(3.0, 0.0, 0.0),
                None,
            )
            .expect("frame"),
        ),
        ..section()
    };
    let SketchPlane::Placed(plane) =
        project_sketch(&placed, &owner, Anchor::Input, NativeOptions::new()).plane
    else {
        panic!("a placed plane");
    };
    assert!(plane.inputs.is_empty());
    let frame = plane.resolved.expect("stored frame");
    assert_eq!(frame.x_axis, UnitVector3::X_AXIS);
    assert_eq!(frame.y_axis, UnitVector3::Y_AXIS);
    assert_eq!(frame.z_axis, UnitVector3::Z_AXIS);
    let SketchPlane::Placed(plane) =
        project_sketch(&section(), &owner, Anchor::Input, NativeOptions::new()).plane
    else {
        panic!("a placed plane");
    };
    assert_eq!(plane.resolved, None);
    assert!(plane.after.is_empty());
    let [input] = plane.inputs.as_slice() else {
        panic!("one support input");
    };
    assert_eq!(input.role, None);
    assert_eq!(input.value, None);
    assert!(matches!(
        &input.reference,
        Some(InputReference::Picks(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            ..
        }))
    ));
}

#[test]
fn the_ends_and_centre_of_an_unread_curve_are_points_with_no_position() {
    let mut points = Points::new(&section_of(vec![curve(
        "native_arc",
        SectionGeometry::Native {
            native_kind: NonBlankString::new("arc").expect("kind"),
        },
        &[4, 5],
    )]))
    .expect("points");
    let start = points
        .at(&id("native_arc"), CurvePoint::Start)
        .expect("start");
    let center = points
        .at(&id("native_arc"), CurvePoint::Center)
        .expect("centre");
    for point in [&start, &center] {
        assert_eq!(Points::position(&points, point), None);
        assert_eq!(
            points.minted[point].definition,
            EntityDefinition::Defined {
                form: Box::new(EntityForm::Native(
                    NonBlankString::new("creo:point").expect("kind")
                )),
                solved: None,
            }
        );
    }
    assert_eq!(
        points.roles[&center],
        [EntityRole {
            of: id("native_arc"),
            role: DefiningRole::Center
        }]
    );
}

#[test]
fn a_saved_entity_names_the_record_of_its_sketch() {
    assert_eq!(
        record(
            &section(),
            Some(&"creo:featdefs:sketch#917:saved_entity#2".to_owned())
        ),
        Some("creo:featdefs:sketch#917".to_owned())
    );
    assert_eq!(
        record(&section(), Some(&"creo:featdefs:sketch#9170".to_owned())),
        Some("creo:featdefs:sketch#9170".to_owned())
    );
}

#[test]
fn a_kind_the_decoder_names_in_the_creo_namespace_keeps_its_name() {
    assert_eq!(creo_kind("creo:segtab:verhor"), "creo:segtab:verhor");
    assert_eq!(creo_kind("radius"), "creo:radius");
}

#[test]
fn a_section_curve_states_its_millimetre_geometry() {
    let inch = cadmpeg_ir::scalar::PositiveReal::new(25.4);
    let stated = |geometry| {
        let read = SectionCurve::read(curve("curve", geometry, &[]), inch).expect("curve");
        project_entity(&section(), &read)
            .expect("entity")
            .definition
    };
    let at = |u, v| FinitePoint2::new(Point2::new(u, v)).expect("point");
    assert_eq!(
        stated(SectionGeometry::line(Point2::new(1.0, 0.0), Point2::new(2.0, 0.0)).expect("line")),
        EntityDefinition::Free(PlanarCurve::Line {
            start: at(25.4, 0.0),
            end: at(50.8, 0.0),
        })
    );
    assert_eq!(
        stated(
            SectionGeometry::reference_line(Point2::new(1.0, 0.0), Point2::new(0.0, 4.0))
                .expect("reference line")
        ),
        EntityDefinition::Free(PlanarCurve::InfiniteLine {
            through: at(25.4, 0.0),
            direction: UnitVector2::new([0.0, 1.0]).expect("direction"),
        })
    );
}
