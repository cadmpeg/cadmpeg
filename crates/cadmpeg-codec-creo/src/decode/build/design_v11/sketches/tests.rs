// SPDX-License-Identifier: Apache-2.0
use crate::decode::section::relation::SameCoordinate;
use crate::decode::section::test_support;
use crate::decode::section::SectionEntity;
use cadmpeg_ir::math::Point2;
use cadmpeg_test_support::ids::mint;

use super::*;
use crate::decode::sketch::axis::SectionAxis;
use cadmpeg_ir::design::ops::sketch::{DefiningRole, DistanceAxis, RadialMeasure, SketchRelation};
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
            &mint::<SketchId>("creo:model:sketch#917"),
            curves,
            Vec::new(),
        )
    }
}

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
    Points::new(&section(), Anchor::Current, &mut Vec::new()).expect("points")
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
fn a_native_relation_keeps_an_operand_whose_entity_is_not_emitted() {
    let SketchRelation::Native { operands, .. } = relation_of(&SectionRelationKind::Native {
        native_kind: NonBlankString::new("creo:relation:99".to_owned()).expect("kind"),
        entities: vec![id("line"), id("refused")],
        parameter: None,
        indexed: false,
    }) else {
        panic!("a native relation");
    };
    let [first, second] = operands.as_slice() else {
        panic!("two operands: {operands:?}");
    };
    assert_eq!(*first, Operand::Entity(id("line")));
    assert!(matches!(second, Operand::Model(_)));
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
fn a_relation_on_the_start_of_a_line_without_endpoint_records_names_a_point_there() {
    let mut points = Points::new(
        &section_of(vec![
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
        ]),
        Anchor::Current,
        &mut Vec::new(),
    )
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
    let start = mint::<SketchEntityId>("creo:model:sketch_end#917:saved:start");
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

fn relation_of(kind: &SectionRelationKind) -> SketchRelation<Planar> {
    match relation(kind, &mut section_points(), &kinds())
        .expect("relation")
        .statement
    {
        Statement::Relations(relation, further) if further.is_empty() => relation,
        statement => panic!("one relation: {statement:#?}"),
    }
}

#[test]
fn disagreeing_curve_endpoint_records_a_loss() {
    let section = section_of(vec![
        curve(
            "joint",
            SectionGeometry::point(Point2::new(0.0, 0.0)).expect("point"),
            &[1],
        ),
        curve(
            "line",
            SectionGeometry::line(Point2::new(5e-6, 0.0), Point2::new(10.0, 0.0)).expect("line"),
            &[1, 2],
        ),
    ]);
    let scan = crate::test_support::empty_container_scan();
    let owners = Owners::new(&scan, &[], std::slice::from_ref(&section)).expect("owners");
    let names = Names::new(&scan, std::iter::empty());
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        project(
            ctx,
            std::slice::from_ref(&section),
            &[],
            &owners,
            &names,
            &mut ir,
            &mut losses,
        )
    })
    .expect("project sketch");
    assert!(
        losses.iter().any(|loss| {
            loss.code == crate::loss::CreoLossCode::SectionEndpointUnjoined.kind()
        }),
        "expected SectionEndpointUnjoined when a curve endpoint disagrees with its stored point: {losses:?}"
    );
}

#[test]
fn a_section_point_requires_construction_on_every_incident_row() {
    let line = |key, construction, ends: &[u32]| SectionEntity {
        construction,
        ..curve(
            key,
            SectionGeometry::Native {
                native_kind: NonBlankString::new("line").expect("kind"),
            },
            ends,
        )
    };
    for other in [None, Some(false), Some(true)] {
        let section = section_of(vec![
            line("diagonal", Some(true), &[1, 2]),
            line("side", other, &[2, 3]),
        ]);
        let mut points = Points::new(&section, Anchor::Current, &mut Vec::new()).expect("points");
        let mut losses = Vec::new();
        points.classify(&section, &mut losses);
        assert_eq!(
            points.minted.get(&minted(1)).expect("start").construction,
            Some(true)
        );
        assert_eq!(
            points.minted.get(&minted(2)).expect("joint").construction,
            (other == Some(true)).then_some(true)
        );
        points.classify(&section, &mut losses);
        assert_eq!(
            losses
                .iter()
                .filter(|note| note.code == CreoLossCode::FeatureSectionConstructionInferred.kind())
                .count(),
            1
        );
    }
}

#[test]
fn real_or_unread_rows_do_not_infer_construction_points() {
    for construction in [None, Some(false), Some(true)] {
        let section = section_of(vec![SectionEntity {
            construction,
            ..curve(
                "line",
                SectionGeometry::Native {
                    native_kind: NonBlankString::new("line").expect("kind"),
                },
                &[1, 2],
            )
        }]);
        let mut points = Points::new(&section, Anchor::Current, &mut Vec::new()).expect("points");
        let mut losses = Vec::new();
        points.classify(&section, &mut losses);
        assert_eq!(
            losses
                .iter()
                .filter(|note| note.code == CreoLossCode::FeatureSectionConstructionInferred.kind())
                .count(),
            usize::from(construction == Some(true))
        );
        assert!(points
            .minted
            .values()
            .all(|point| point.construction == (construction == Some(true)).then_some(true)));
    }
}

#[test]
fn a_center_without_an_endpoint_record_has_no_construction_class() {
    let section = section_of(vec![SectionEntity {
        construction: Some(true),
        ..curve(
            "circle",
            SectionGeometry::Native {
                native_kind: NonBlankString::new("circle").expect("kind"),
            },
            &[],
        )
    }]);
    let mut points = Points::new(&section, Anchor::Current, &mut Vec::new()).expect("points");
    let center = points
        .at(&id("circle"), CurvePoint::Center)
        .expect("center");
    let mut losses = Vec::new();
    points.classify(&section, &mut losses);
    assert_eq!(
        points
            .minted
            .get(&center)
            .expect("center entity")
            .construction,
        None
    );
    assert!(losses.is_empty());
}

#[test]
fn stored_class_wins_over_outline_membership_and_unread_class_uses_it() {
    for stored in [None, Some(false), Some(true)] {
        for outlined in [false, true] {
            let mut section = section_of(vec![SectionEntity {
                construction: stored,
                ..curve(
                    "line",
                    SectionGeometry::Native {
                        native_kind: NonBlankString::new("line").expect("kind"),
                    },
                    &[],
                )
            }]);
            if outlined {
                section
                    .profiles
                    .push(vec![crate::decode::section::SectionUse {
                        entity: id("line"),
                        reversed: false,
                    }]);
            }
            let curve = section.curves.first().expect("curve");
            let mut losses = Vec::new();
            let entity = project_entity(&section, curve, &mut losses).expect("project entity");
            assert_eq!(
                losses
                    .iter()
                    .filter(
                        |note| note.code == CreoLossCode::FeatureSectionConstructionInferred.kind()
                    )
                    .count(),
                usize::from(stored.is_none())
            );
            assert_eq!(entity.construction, Some(stored.unwrap_or(!outlined)));
        }
    }
}

#[test]
fn relation_rejects_parameter_with_mismatched_quantity() {
    let param = parameter("angle");
    let mut kinds = std::collections::BTreeMap::new();
    kinds.insert(param.clone(), ValueKind::Quantity(Quantity::ANGLE));
    let kind = SectionRelationKind::Diameter {
        entity: id("arc"),
        parameter: param,
    };
    let stated = relation(&kind, &mut section_points(), &kinds).expect("relation");
    assert!(
        stated.unread,
        "mismatched Angle vs Length must stay unbound"
    );
}
