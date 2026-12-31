// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::construction::{ConstructionInput, InputReference};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{Anchor, Picks};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_test_support::losses::charged_kind;

use super::super::tests::{history, operation, project_history};
use super::*;
use crate::loss::NxLossCode;
use crate::native::operation::{
    Definition, Operation, SketchEntityContent, SketchEntityKind, SketchEntityRecord,
};

const SKETCH: &str = "nx:feature-history:sketch#a";

fn entity(key: &str, kind: SketchEntityKind) -> SketchEntityRecord {
    SketchEntityRecord {
        id: SketchEntityId::mint(format!("nx:feature-history:sketch-entity#{key}")).unwrap(),
        content: SketchEntityContent::Native(kind),
        roles: Vec::new(),
        native_ref: Some(format!("nx:feature-history:point#{key}")),
        source_offset: 0,
    }
}

fn sketch(entities: Vec<SketchEntityRecord>) -> Operation {
    let entities_unprojected = entities.is_empty();
    let record = SketchRecord {
        id: SketchId::mint(SKETCH).unwrap(),
        name: None,
        plane: None,
        native_ref: "nx:feature-history:operation-label#a".to_owned(),
        entities,
        entities_unprojected,
        constraints: Vec::new(),
        constraint_list_decoded: false,
        unread_constraint_count: 0,
        frame: None,
    };
    operation("a", "SKETCH", Definition::Sketch(record))
}

fn projected(operation: Operation) -> (CadIr, Vec<LossNote>) {
    let mut ir = CadIr::empty();
    let losses = project_history(&mut ir, &history(vec![operation]));
    let findings = cadmpeg_check::validate::validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Design)
        .map(|finding| finding.message)
        .collect::<Vec<_>>();
    assert_eq!(findings, Vec::<String>::new());
    (ir, losses)
}

fn unprojected(losses: &[LossNote]) -> Vec<&str> {
    charged_kind(losses, &NxLossCode::SketchDesignUnprojected.kind())
}

#[test]
fn a_sketch_operation_states_its_sketch_with_its_native_points() {
    let (ir, losses) = projected(sketch(vec![
        entity("g0", SketchEntityKind::PointGroup),
        entity("p1", SketchEntityKind::FixedPoint),
    ]));
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature");
    };
    assert_eq!(
        feature.definition.operation,
        FeatureOperation::Sketch(SketchId::mint(SKETCH).unwrap())
    );
    assert_eq!(feature.name.as_deref(), Some("SKETCH"));
    assert_eq!(feature.unstated, Some(Unstated::Members));
    let [sketch] = ir.design.sketches.as_slice() else {
        panic!("one design sketch");
    };
    assert_eq!(sketch.owner.as_str(), "nx:feature-history:feature#a");
    assert_eq!(sketch.name, None);
    assert!(sketch.source_settings.is_empty());
    assert_eq!(
        sketch
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("nx:feature-history:operation-label#a")
    );
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("a placed plane");
    };
    assert_eq!(plane.resolved, None);
    let [ConstructionInput {
        role: None,
        reference: Some(InputReference::Picks(selection)),
        value: None,
        reversed: None,
    }] = plane.inputs.as_slice()
    else {
        panic!("one unread support input");
    };
    assert_eq!(selection.at, Anchor::Input);
    assert_eq!(selection.picks, Picks::Unread);

    let entities = ir
        .design
        .sketch_entities
        .iter()
        .map(|entity| {
            let EntityDefinition::Defined { form, solved: None } = &entity.definition else {
                panic!("a defined entity with no solved curve");
            };
            let EntityForm::Native(kind) = form.as_ref() else {
                panic!("a native entity");
            };
            (
                entity.id.as_str(),
                entity.sketch.as_str(),
                kind.as_str(),
                entity.construction,
                entity
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        entities,
        [
            (
                "nx:feature-history:sketch-entity#g0",
                SKETCH,
                "nx:nx-point-group",
                None,
                Some("nx:feature-history:point#g0")
            ),
            (
                "nx:feature-history:sketch-entity#p1",
                SKETCH,
                "nx:nx-fixed-point",
                None,
                Some("nx:feature-history:point#p1")
            ),
        ]
    );
    assert_eq!(unprojected(&losses), Vec::<&str>::new());
}

#[test]
fn a_sketch_of_no_read_entity_is_stated_and_charges_a_loss_naming_it() {
    let (ir, losses) = projected(sketch(Vec::new()));
    assert_eq!(ir.design.sketches.len(), 1);
    assert!(ir.design.sketch_entities.is_empty());
    assert_eq!(
        unprojected(&losses),
        ["The decoder reads no entity of the sketch of NX feature nx:feature-history:feature#a."]
    );
}

#[test]
fn the_uses_of_a_sketch_operation_are_options_of_its_sketch() {
    let mut operation = sketch(Vec::new());
    operation.uses = vec![crate::native::operation::ParameterUse {
        id: "nx:feature-history:parameter-use#a-p1".to_owned(),
        expression: "nx:om-entry-0:expression#p1".to_owned(),
    }];
    let mut ir = CadIr::empty();
    super::super::tests::install_expressions(&mut ir, &[("p1", "p1", "10", None)]);
    project_history(&mut ir, &history(vec![operation]));
    assert_eq!(
        ir.design.sketches[0].native_options["nx:feature-history:parameter-use#a-p1"],
        NativeOption::Length(Dimension::Parameter(ir.design.parameters[0].id.clone()))
    );
}

#[test]
fn a_solved_planar_sketch_states_plane_name_and_free_curves_without_native_loss() {
    use cadmpeg_ir::design::construction::FrameValue;
    use cadmpeg_ir::design::ops::sketch::{PlanarCurve, SketchOrigin};
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::scalar::{Angle, PositiveLength};
    use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, UnitVector3};

    let plane = FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 5.0)).unwrap(),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    let solved_entity = |key: &str, curve: PlanarCurve| SketchEntityRecord {
        id: SketchEntityId::mint(format!("nx:feature-history:sketch-entity#{key}")).unwrap(),
        content: SketchEntityContent::Solved(curve),
        roles: Vec::new(),
        native_ref: None,
        source_offset: 100,
    };
    let record = SketchRecord {
        id: SketchId::mint(SKETCH).unwrap(),
        name: Some("SKETCH_000".to_owned()),
        plane: Some(plane.clone()),
        native_ref: "nx:feature-history:operation-label#a".to_owned(),
        entities_unprojected: false,
        constraints: Vec::new(),
        constraint_list_decoded: false,
        unread_constraint_count: 0,
        frame: None,
        entities: vec![
            solved_entity(
                "l1",
                PlanarCurve::Line {
                    start: FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap(),
                    end: FinitePoint2::new(Point2 { u: 10.0, v: 0.0 }).unwrap(),
                },
            ),
            solved_entity(
                "c1",
                PlanarCurve::Circle {
                    center: FinitePoint2::new(Point2 { u: 5.0, v: 5.0 }).unwrap(),
                    radius: PositiveLength::new(2.5).unwrap(),
                },
            ),
            solved_entity(
                "a1",
                PlanarCurve::Arc {
                    center: FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap(),
                    radius: PositiveLength::new(3.0).unwrap(),
                    start: Angle::new(0.0).unwrap(),
                    end: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
                },
            ),
            solved_entity(
                "p1",
                PlanarCurve::Point(FinitePoint2::new(Point2 { u: 1.0, v: 2.0 }).unwrap()),
            ),
        ],
    };

    let (ir, losses) = projected(operation("a", "SKETCH", Definition::Sketch(record)));
    assert_eq!(ir.design.sketches.len(), 1);
    assert_eq!(
        ir.design.sketches[0].source_settings["nx:sketch_name"],
        NativeOption::Text(Dimension::Literal(
            cadmpeg_core::text::NonBlankString::new("SKETCH_000".to_owned()).unwrap()
        ))
    );
    assert_eq!(ir.design.sketches[0].origin, Some(SketchOrigin::Stored));
    let SketchPlane::Placed(placed) = &ir.design.sketches[0].plane else {
        panic!("expected placed sketch plane");
    };
    assert_eq!(placed.resolved.as_ref(), Some(&plane));
    assert_eq!(ir.design.sketch_entities.len(), 4);
    assert!(ir
        .design
        .sketch_entities
        .iter()
        .all(|e| matches!(e.definition, EntityDefinition::Free(_))));
    assert_eq!(unprojected(&losses), Vec::<&str>::new());
    assert_eq!(
        charged_kind(&losses, &NxLossCode::SketchNativeSemantics.kind()),
        Vec::<&str>::new()
    );
}

#[test]
fn empty_sketch_with_decoded_geometry_list_is_not_charged_as_unprojected() {
    use cadmpeg_ir::design::construction::FrameValue;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

    let plane = FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };

    let genuinely_empty = SketchRecord {
        id: SketchId::mint(SKETCH).unwrap(),
        name: Some("SKETCH_EMPTY".to_owned()),
        plane: Some(plane.clone()),
        native_ref: "nx:feature-history:operation-label#empty".to_owned(),
        entities: Vec::new(),
        entities_unprojected: false,
        constraints: Vec::new(),
        constraint_list_decoded: true,
        unread_constraint_count: 0,
        frame: None,
    };
    let (ir_empty, losses_empty) = projected(operation(
        "empty",
        "SKETCH",
        Definition::Sketch(genuinely_empty),
    ));
    assert_eq!(ir_empty.design.sketches.len(), 1);
    assert!(ir_empty.design.sketch_entities.is_empty());
    assert_eq!(unprojected(&losses_empty), Vec::<&str>::new());

    let unread_sketch = SketchRecord {
        id: SketchId::mint(SKETCH).unwrap(),
        name: Some("SKETCH_UNREAD".to_owned()),
        plane: Some(plane),
        native_ref: "nx:feature-history:operation-label#unread".to_owned(),
        entities: Vec::new(),
        entities_unprojected: true,
        constraints: Vec::new(),
        constraint_list_decoded: false,
        unread_constraint_count: 0,
        frame: None,
    };
    let (_ir_unread, losses_unread) = projected(operation(
        "unread",
        "SKETCH",
        Definition::Sketch(unread_sketch),
    ));
    assert_eq!(
        unprojected(&losses_unread),
        vec!["The decoder reads no entity of the sketch of NX feature nx:feature-history:feature#unread."]
    );
}

#[test]
fn ellipse_entity_projects_and_validates_in_neutral_ir() {
    use cadmpeg_ir::design::construction::FrameValue;
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, UnitVector2, UnitVector3};

    let plane = FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    let record = SketchRecord {
        id: SketchId::mint(SKETCH).unwrap(),
        name: Some("SKETCH_ELLIPSE".to_owned()),
        plane: Some(plane),
        native_ref: "nx:feature-history:operation-label#el".to_owned(),
        entities_unprojected: false,
        constraints: Vec::new(),
        constraint_list_decoded: false,
        unread_constraint_count: 0,
        frame: None,
        entities: vec![SketchEntityRecord {
            id: SketchEntityId::mint("nx:feature-history:sketch-entity#e1").unwrap(),
            content: SketchEntityContent::Solved(PlanarCurve::Ellipse {
                center: FinitePoint2::new(Point2 { u: 1.0, v: 2.0 }).unwrap(),
                major: UnitVector2::new([1.0, 0.0]).unwrap(),
                radii: [
                    PositiveLength::new(6.0).unwrap(),
                    PositiveLength::new(3.0).unwrap(),
                ],
                range: None,
            }),
            roles: Vec::new(),
            native_ref: None,
            source_offset: 100,
        }],
    };
    let (ir, losses) = projected(operation("el", "SKETCH", Definition::Sketch(record)));
    assert_eq!(ir.design.sketch_entities.len(), 1);
    assert_eq!(unprojected(&losses), Vec::<&str>::new());
    let findings = cadmpeg_check::validate::validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.check == cadmpeg_ir::report::check::Check::Design)
        .collect::<Vec<_>>();
    assert!(findings.is_empty(), "unexpected findings: {findings:?}");
}

#[test]
fn decoded_constraints_lower_and_charge_unread_honestly() {
    use cadmpeg_ir::design::construction::FrameValue;
    use cadmpeg_ir::design::ids::SketchConstraintId;
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::scalar::{Angle, FinitePoint2, FinitePoint3, PositiveLength, UnitVector3};

    use crate::native::operation::{
        SketchConstraintKind, SketchConstraintOperand, SketchConstraintRecord,
    };

    let plane = FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    let l1 = SketchEntityId::mint("nx:feature-history:sketch-entity#l1").unwrap();
    let l2 = SketchEntityId::mint("nx:feature-history:sketch-entity#l2").unwrap();
    let l3 = SketchEntityId::mint("nx:feature-history:sketch-entity#l3").unwrap();
    let c1 = SketchEntityId::mint("nx:feature-history:sketch-entity#c1").unwrap();
    let c2 = SketchEntityId::mint("nx:feature-history:sketch-entity#c2").unwrap();
    let mk_ent = |id: &SketchEntityId, curve: PlanarCurve| SketchEntityRecord {
        id: id.clone(),
        content: SketchEntityContent::Solved(curve),
        roles: Vec::new(),
        native_ref: None,
        source_offset: 100,
    };
    let mk_con = |k: &str, kind: SketchConstraintKind| SketchConstraintRecord {
        id: SketchConstraintId::mint(format!("nx:feature-history:sketch-constraint#{k}")).unwrap(),
        kind,
        source_offset: 200,
    };
    let constraints = vec![
        mk_con("h", SketchConstraintKind::Horizontal(l1.clone())),
        mk_con("v", SketchConstraintKind::Vertical(l2.clone())),
        mk_con(
            "par",
            SketchConstraintKind::Parallel(l1.clone(), l3.clone()),
        ),
        mk_con(
            "perp",
            SketchConstraintKind::Perpendicular(l1.clone(), l2.clone()),
        ),
        mk_con(
            "col",
            SketchConstraintKind::Collinear(l1.clone(), l3.clone()),
        ),
        mk_con("tan", SketchConstraintKind::Tangent(l1.clone(), c1.clone())),
        mk_con("eq", SketchConstraintKind::Equal(c1.clone(), c2.clone())),
        mk_con("fix", SketchConstraintKind::Fixed(l1.clone())),
        mk_con(
            "rad",
            SketchConstraintKind::Radial {
                entity: c1.clone(),
                diameter: false,
                value: PositiveLength::new(2.5).unwrap(),
            },
        ),
        mk_con(
            "dia",
            SketchConstraintKind::Radial {
                entity: c2.clone(),
                diameter: true,
                value: PositiveLength::new(5.0).unwrap(),
            },
        ),
        mk_con(
            "ang",
            SketchConstraintKind::Angle {
                a: SketchConstraintOperand::Entity(l1.clone()),
                b: SketchConstraintOperand::FrameXAxis,
                value: Angle::new(0.0).unwrap(),
            },
        ),
    ];
    let entities = vec![
        mk_ent(
            &l1,
            PlanarCurve::Line {
                start: FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap(),
                end: FinitePoint2::new(Point2 { u: 10.0, v: 0.0 }).unwrap(),
            },
        ),
        mk_ent(
            &l2,
            PlanarCurve::Line {
                start: FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap(),
                end: FinitePoint2::new(Point2 { u: 0.0, v: 10.0 }).unwrap(),
            },
        ),
        mk_ent(
            &l3,
            PlanarCurve::Line {
                start: FinitePoint2::new(Point2 { u: 10.0, v: 0.0 }).unwrap(),
                end: FinitePoint2::new(Point2 { u: 20.0, v: 0.0 }).unwrap(),
            },
        ),
        mk_ent(
            &c1,
            PlanarCurve::Circle {
                center: FinitePoint2::new(Point2 { u: 0.0, v: 2.5 }).unwrap(),
                radius: PositiveLength::new(2.5).unwrap(),
            },
        ),
        mk_ent(
            &c2,
            PlanarCurve::Circle {
                center: FinitePoint2::new(Point2 { u: 5.0, v: 5.0 }).unwrap(),
                radius: PositiveLength::new(2.5).unwrap(),
            },
        ),
    ];

    let full = SketchRecord {
        id: SketchId::mint(SKETCH).unwrap(),
        name: None,
        plane: Some(plane.clone()),
        native_ref: "nx:feature-history:operation-label#full".to_owned(),
        entities: entities.clone(),
        entities_unprojected: false,
        constraints: constraints.clone(),
        constraint_list_decoded: true,
        unread_constraint_count: 0,
        frame: None,
    };
    let (ir, losses) = projected(operation("full", "SKETCH", Definition::Sketch(full)));
    assert_eq!(ir.design.sketch_constraints.len(), 11);
    assert_eq!(
        charged_kind(&losses, &NxLossCode::SketchConstraintsUnread.kind()),
        Vec::<&str>::new()
    );
    let findings = cadmpeg_check::validate::validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.check == cadmpeg_ir::report::check::Check::Design)
        .collect::<Vec<_>>();
    assert!(findings.is_empty(), "unexpected findings: {findings:?}");

    let partial = SketchRecord {
        id: SketchId::mint(SKETCH).unwrap(),
        name: None,
        plane: Some(plane),
        native_ref: "nx:feature-history:operation-label#part".to_owned(),
        entities,
        entities_unprojected: false,
        constraints,
        constraint_list_decoded: true,
        unread_constraint_count: 2,
        frame: None,
    };
    let (_ir, partial_losses) = projected(operation("part", "SKETCH", Definition::Sketch(partial)));
    assert_eq!(
        charged_kind(&partial_losses, &NxLossCode::SketchConstraintsUnread.kind()),
        ["The decoder does not read every constraint or dimension of the 1 NX sketch(es)."]
    );
}

#[test]
fn coincident_concentric_distance_and_vertex_roles_lower_cleanly() {
    use cadmpeg_ir::design::construction::FrameValue;
    use cadmpeg_ir::design::ids::SketchConstraintId;
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::scalar::{
        FinitePoint2, FinitePoint3, NonNegativeLength, PositiveLength, UnitVector3,
    };

    use crate::native::operation::{
        SketchConstraintKind, SketchConstraintOperand, SketchConstraintRecord,
    };
    use crate::om::sketch_constraints::DistanceDirection;
    use cadmpeg_ir::design::stated_relation::CurvePoint;

    let plane = FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    let l1 = SketchEntityId::mint("nx:feature-history:sketch-entity#l1").unwrap();
    let v1s = SketchEntityId::mint("nx:feature-history:sketch-entity#v1s").unwrap();
    let v1e = SketchEntityId::mint("nx:feature-history:sketch-entity#v1e").unwrap();
    let c1 = SketchEntityId::mint("nx:feature-history:sketch-entity#c1").unwrap();
    let c2 = SketchEntityId::mint("nx:feature-history:sketch-entity#c2").unwrap();
    let c1c = SketchEntityId::mint("nx:feature-history:sketch-entity#c1c").unwrap();
    let mk_con = |k: &str, kind: SketchConstraintKind| SketchConstraintRecord {
        id: SketchConstraintId::mint(format!("nx:feature-history:sketch-constraint#{k}")).unwrap(),
        kind,
        source_offset: 200,
    };
    let entities = vec![
        SketchEntityRecord {
            id: l1.clone(),
            content: SketchEntityContent::Solved(PlanarCurve::Line {
                start: FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap(),
                end: FinitePoint2::new(Point2 { u: 10.0, v: 0.0 }).unwrap(),
            }),
            roles: Vec::new(),
            native_ref: None,
            source_offset: 100,
        },
        SketchEntityRecord {
            id: v1s.clone(),
            content: SketchEntityContent::Solved(PlanarCurve::Point(
                FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap(),
            )),
            roles: vec![(l1.clone(), CurvePoint::Start)],
            native_ref: None,
            source_offset: 101,
        },
        SketchEntityRecord {
            id: v1e.clone(),
            content: SketchEntityContent::Solved(PlanarCurve::Point(
                FinitePoint2::new(Point2 { u: 10.0, v: 0.0 }).unwrap(),
            )),
            roles: vec![(l1.clone(), CurvePoint::End)],
            native_ref: None,
            source_offset: 102,
        },
        SketchEntityRecord {
            id: c1.clone(),
            content: SketchEntityContent::Solved(PlanarCurve::Circle {
                center: FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap(),
                radius: PositiveLength::new(5.0).unwrap(),
            }),
            roles: Vec::new(),
            native_ref: None,
            source_offset: 103,
        },
        SketchEntityRecord {
            id: c2.clone(),
            content: SketchEntityContent::Solved(PlanarCurve::Circle {
                center: FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap(),
                radius: PositiveLength::new(8.0).unwrap(),
            }),
            roles: Vec::new(),
            native_ref: None,
            source_offset: 104,
        },
        SketchEntityRecord {
            id: c1c.clone(),
            content: SketchEntityContent::Solved(PlanarCurve::Point(
                FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap(),
            )),
            roles: vec![(c1.clone(), CurvePoint::Center)],
            native_ref: None,
            source_offset: 105,
        },
    ];
    let constraints = vec![
        mk_con(
            "coin-pt",
            SketchConstraintKind::Coincident(
                SketchConstraintOperand::Entity(v1s.clone()),
                SketchConstraintOperand::Entity(c1c.clone()),
            ),
        ),
        mk_con(
            "coin-crv",
            SketchConstraintKind::Coincident(
                SketchConstraintOperand::Entity(v1s.clone()),
                SketchConstraintOperand::Entity(l1.clone()),
            ),
        ),
        mk_con(
            "conc",
            SketchConstraintKind::Concentric(c1.clone(), c2.clone()),
        ),
        mk_con(
            "dist-a",
            SketchConstraintKind::Distance {
                a: SketchConstraintOperand::Entity(v1s.clone()),
                b: SketchConstraintOperand::Entity(v1e.clone()),
                along: DistanceDirection::Aligned,
                value: NonNegativeLength::new(10.0).unwrap(),
            },
        ),
        mk_con(
            "dist-h",
            SketchConstraintKind::Distance {
                a: SketchConstraintOperand::Entity(v1s.clone()),
                b: SketchConstraintOperand::Entity(v1e.clone()),
                along: DistanceDirection::Horizontal,
                value: NonNegativeLength::new(10.0).unwrap(),
            },
        ),
        mk_con(
            "dist-v",
            SketchConstraintKind::Distance {
                a: SketchConstraintOperand::Entity(v1s.clone()),
                b: SketchConstraintOperand::Entity(c1c.clone()),
                along: DistanceDirection::Vertical,
                value: NonNegativeLength::new(0.0).unwrap(),
            },
        ),
        mk_con(
            "eq-dist",
            SketchConstraintKind::EqualDistance {
                first: [
                    SketchConstraintOperand::Entity(v1s.clone()),
                    SketchConstraintOperand::Entity(v1e.clone()),
                ],
                second: [
                    SketchConstraintOperand::Entity(c1c.clone()),
                    SketchConstraintOperand::Entity(v1e.clone()),
                ],
            },
        ),
        mk_con("fix-vtx", SketchConstraintKind::Fixed(v1s.clone())),
    ];
    let record = SketchRecord {
        id: SketchId::mint(SKETCH).unwrap(),
        name: None,
        plane: Some(plane),
        native_ref: "nx:feature-history:operation-label#vtx".to_owned(),
        entities,
        entities_unprojected: false,
        constraints,
        constraint_list_decoded: true,
        unread_constraint_count: 0,
        frame: None,
    };
    let (ir, losses) = projected(operation("vtx", "SKETCH", Definition::Sketch(record)));
    assert_eq!(ir.design.sketch_constraints.len(), 8);
    assert_eq!(
        charged_kind(&losses, &NxLossCode::SketchConstraintsUnread.kind()),
        Vec::<&str>::new()
    );
    let findings = cadmpeg_check::validate::validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.check == cadmpeg_ir::report::check::Check::Design)
        .collect::<Vec<_>>();
    assert!(findings.is_empty(), "unexpected findings: {findings:?}");
}

#[test]
fn projects_symmetric_constraints_and_passes_validation() {
    use cadmpeg_ir::design::construction::FrameValue;
    use cadmpeg_ir::design::ids::SketchConstraintId;
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, UnitVector3};

    use crate::native::operation::{
        SketchConstraintKind, SketchConstraintOperand, SketchConstraintRecord,
    };

    let plane = FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    let p_a = SketchEntityId::mint("nx:feature-history:sketch-entity#pa").unwrap();
    let p_b = SketchEntityId::mint("nx:feature-history:sketch-entity#pb").unwrap();
    let p_c = SketchEntityId::mint("nx:feature-history:sketch-entity#pc").unwrap();
    let axis = SketchEntityId::mint("nx:feature-history:sketch-entity#axis").unwrap();
    let mk_pt = |id: &SketchEntityId, u: f64, v: f64, off: u64| SketchEntityRecord {
        id: id.clone(),
        content: SketchEntityContent::Solved(PlanarCurve::Point(
            FinitePoint2::new(Point2 { u, v }).unwrap(),
        )),
        roles: Vec::new(),
        native_ref: None,
        source_offset: off,
    };
    let entities = vec![
        mk_pt(&p_a, 3.0, 4.0, 100),
        mk_pt(&p_b, -3.0, 4.0, 101),
        mk_pt(&p_c, 3.0, -4.0, 102),
        SketchEntityRecord {
            id: axis.clone(),
            content: SketchEntityContent::Solved(PlanarCurve::Line {
                start: FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap(),
                end: FinitePoint2::new(Point2 { u: 0.0, v: 10.0 }).unwrap(),
            }),
            roles: Vec::new(),
            native_ref: None,
            source_offset: 103,
        },
    ];
    let mk_con = |tag: &str, kind: SketchConstraintKind| SketchConstraintRecord {
        id: SketchConstraintId::mint(format!("nx:feature-history:sketch-constraint#{tag}"))
            .unwrap(),
        kind,
        source_offset: 200,
    };
    let constraints = vec![
        mk_con(
            "sym-line",
            SketchConstraintKind::Symmetric {
                a: SketchConstraintOperand::Entity(p_a.clone()),
                b: SketchConstraintOperand::Entity(p_b),
                about: SketchConstraintOperand::Entity(axis),
            },
        ),
        mk_con(
            "sym-x",
            SketchConstraintKind::Symmetric {
                a: SketchConstraintOperand::Entity(p_a),
                b: SketchConstraintOperand::Entity(p_c),
                about: SketchConstraintOperand::FrameXAxis,
            },
        ),
    ];
    let record = SketchRecord {
        id: SketchId::mint(SKETCH).unwrap(),
        name: None,
        plane: Some(plane),
        native_ref: "nx:feature-history:operation-label#sym".to_owned(),
        entities,
        entities_unprojected: false,
        constraints,
        constraint_list_decoded: true,
        unread_constraint_count: 0,
        frame: None,
    };
    let (ir, losses) = projected(operation("sym", "SKETCH", Definition::Sketch(record)));
    assert_eq!(ir.design.sketch_constraints.len(), 2);
    assert_eq!(
        charged_kind(&losses, &NxLossCode::SketchConstraintsUnread.kind()),
        Vec::<&str>::new()
    );
    let findings = cadmpeg_check::validate::validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.check == cadmpeg_ir::report::check::Check::Design)
        .collect::<Vec<_>>();
    assert!(findings.is_empty(), "unexpected findings: {findings:?}");
}

#[test]
fn projects_frame_origin_offset_and_pattern_constraints_and_passes_validation() {
    use cadmpeg_ir::design::construction::FrameValue;
    use cadmpeg_ir::design::ids::SketchConstraintId;
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::scalar::{
        Angle, FinitePoint2, FinitePoint3, Length, NonNegativeLength, PositiveLength, UnitVector3,
    };

    use crate::native::operation::{
        SketchConstraintKind, SketchConstraintOperand, SketchConstraintRecord,
        SketchPatternInstanceRecord, SketchPatternLayoutRecord,
    };
    use crate::om::sketch_constraints::DistanceDirection;

    let plane = FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    let l0 = SketchEntityId::mint("nx:feature-history:sketch-entity#l0").unwrap();
    let l1 = SketchEntityId::mint("nx:feature-history:sketch-entity#l1").unwrap();
    let c0 = SketchEntityId::mint("nx:feature-history:sketch-entity#c0").unwrap();
    let c1 = SketchEntityId::mint("nx:feature-history:sketch-entity#c1").unwrap();
    let c2 = SketchEntityId::mint("nx:feature-history:sketch-entity#c2").unwrap();
    let mk_line = |id: &SketchEntityId, y: f64, off: u64| SketchEntityRecord {
        id: id.clone(),
        content: SketchEntityContent::Solved(PlanarCurve::Line {
            start: FinitePoint2::new(Point2 { u: 0.0, v: y }).unwrap(),
            end: FinitePoint2::new(Point2 { u: 4.0, v: y }).unwrap(),
        }),
        roles: Vec::new(),
        native_ref: None,
        source_offset: off,
    };
    let mk_circ = |id: &SketchEntityId, x: f64, y: f64, off: u64| SketchEntityRecord {
        id: id.clone(),
        content: SketchEntityContent::Solved(PlanarCurve::Circle {
            center: FinitePoint2::new(Point2 { u: x, v: y }).unwrap(),
            radius: PositiveLength::new(0.5).unwrap(),
        }),
        roles: Vec::new(),
        native_ref: None,
        source_offset: off,
    };
    let entities = vec![
        mk_line(&l0, 0.0, 100),
        mk_line(&l1, 1.0, 101),
        mk_circ(&c0, 2.0, 0.0, 102),
        mk_circ(&c1, 4.0, 0.0, 103),
        mk_circ(&c2, 0.0, 2.0, 104),
    ];
    let mk_con = |tag: &str, kind: SketchConstraintKind| SketchConstraintRecord {
        id: SketchConstraintId::mint(format!("nx:feature-history:sketch-constraint#{tag}"))
            .unwrap(),
        kind,
        source_offset: 200,
    };
    let constraints = vec![
        mk_con(
            "dist-origin",
            SketchConstraintKind::Distance {
                a: SketchConstraintOperand::Entity(l1.clone()),
                b: SketchConstraintOperand::FrameOrigin,
                along: DistanceDirection::Aligned,
                value: NonNegativeLength::new(1.0).unwrap(),
            },
        ),
        mk_con(
            "offset",
            SketchConstraintKind::Offset {
                pairs: vec![[l0, l1]],
                distance: Length::new(1.0).unwrap(),
            },
        ),
        mk_con(
            "pat-lin",
            SketchConstraintKind::Pattern {
                seeds: vec![c0.clone()],
                layout: SketchPatternLayoutRecord::Linear {
                    angle: Angle::new(0.0).unwrap(),
                    pitch: PositiveLength::new(2.0).unwrap(),
                    count: 2,
                },
                instances: vec![SketchPatternInstanceRecord {
                    index: 1,
                    entities: vec![c1],
                }],
            },
        ),
        mk_con(
            "pat-circ",
            SketchConstraintKind::Pattern {
                seeds: vec![c0],
                layout: SketchPatternLayoutRecord::Circular {
                    center: SketchConstraintOperand::FrameOrigin,
                    pitch: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
                    count: 2,
                },
                instances: vec![SketchPatternInstanceRecord {
                    index: 1,
                    entities: vec![c2],
                }],
            },
        ),
    ];
    let record = SketchRecord {
        id: SketchId::mint(SKETCH).unwrap(),
        name: None,
        plane: Some(plane),
        native_ref: "nx:feature-history:operation-label#w14".to_owned(),
        entities,
        entities_unprojected: false,
        constraints,
        constraint_list_decoded: true,
        unread_constraint_count: 0,
        frame: None,
    };
    let (ir, losses) = projected(operation("w14", "SKETCH", Definition::Sketch(record)));
    assert_eq!(ir.design.sketch_constraints.len(), 4);
    assert_eq!(
        charged_kind(&losses, &NxLossCode::SketchConstraintsUnread.kind()),
        Vec::<&str>::new()
    );
    let findings = cadmpeg_check::validate::validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.check == cadmpeg_ir::report::check::Check::Design)
        .collect::<Vec<_>>();
    assert!(findings.is_empty(), "unexpected findings: {findings:?}");
}
