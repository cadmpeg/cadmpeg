//! The sketch relations that a constraint record states, and the dimensions they bind.

use super::super::{project, Sketches};
use super::*;

/// The relations that [`model`] with the offsets `offsets` of the lines
/// `a` and `b` to the lines `c` and `d` states, and its losses, where
/// `width` is a design parameter of the scope.
fn offsets(offsets: Vec<(&str, [bool; 2], Option<bool>)>) -> (Vec<Stated<Planar>>, Vec<LossNote>) {
    let mut model = model();
    for (key, v) in [("a", 0.0), ("b", 4.0), ("c", 2.0), ("d", 6.0)] {
        model.entities.push(drawn(
            key,
            SketchGeometry::line(Point2::new(0.0, v), Point2::new(10.0, v)),
        ));
    }
    for (key, reversed, negated) in offsets {
        let pair = |source: &str, result: &str, source_reversed| SketchOffsetPair {
            source: eid(source),
            result: eid(result),
            source_reversed,
        };
        model.constraints.push(related(
            key,
            SketchConstraintDefinition::Offset {
                pairs: vec![pair("a", "c", reversed[0]), pair("b", "d", reversed[1])],
                distance: Length::new(2.0).unwrap(),
                parameter: negated.map(|negated| OffsetParameter {
                    id: bind("width"),
                    negated,
                }),
            },
        ));
    }
    let parameters = in_scope(&["width"]);
    let parameters = parameters.iter().collect::<Vec<_>>();
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = Sketches::default();
    let mut losses = Vec::new();
    project(
        &scope(&model, &BTreeSet::new(), &parameters),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    (out.constraints, losses)
}

fn offset_relation(constraints: &[Stated<Planar>], key: &str) -> SketchRelation<Planar> {
    constraints
        .iter()
        .find(|candidate| candidate.id.as_str() == constraint(key))
        .unwrap()
        .relation
        .clone()
}

fn offset_of(distance: Dimension<Length>) -> SketchRelation<Planar> {
    SketchRelation::Offset(SketchOffset {
        pairs: vec![[eid("a"), eid("c")], [eid("b"), eid("d")]],
        distance,
    })
}

#[test]
fn an_offset_binds_its_parameter_with_the_sign_of_its_source_orientation() {
    let width = bind("width");
    let cases = [
        ("forward", false, false, Dimension::Parameter(width.clone())),
        ("against", false, true, Dimension::Negated(width.clone())),
        ("reversed", true, false, Dimension::Negated(width.clone())),
        ("both", true, true, Dimension::Parameter(width.clone())),
    ];
    let (constraints, losses) = offsets(
        cases
            .iter()
            .map(|(key, reversed, negated, _)| (*key, [*reversed; 2], Some(*negated)))
            .collect(),
    );
    for (key, _, _, distance) in cases {
        assert_eq!(offset_relation(&constraints, key), offset_of(distance));
        for code in [
            F3dLossCode::DesignSketchRelationNative,
            F3dLossCode::DesignSketchDimensionUnbound,
        ] {
            assert!(!names(&losses, code, &constraint(key)), "{losses:#?}");
        }
    }
}

#[test]
fn an_offset_without_a_parameter_states_its_signed_distance() {
    let (constraints, _) = offsets(vec![
        ("forward", [false; 2], None),
        ("reversed", [true; 2], None),
    ]);
    for (key, distance) in [("forward", 2.0), ("reversed", -2.0)] {
        assert_eq!(
            offset_relation(&constraints, key),
            offset_of(Dimension::Literal(Length::new(distance).unwrap()))
        );
    }
}

#[test]
fn a_mixed_direction_offset_keeps_each_pair_and_its_parameter_sign() {
    for reversed in [[false, true], [true, false]] {
        for negated in [false, true] {
            let (constraints, losses) = offsets(vec![("mixed", reversed, Some(negated))]);
            let parts = constraints
                .iter()
                .filter(|constraint| matches!(constraint.relation, SketchRelation::Offset(_)))
                .collect::<Vec<_>>();
            assert_eq!(parts.len(), 2);
            let distance = if reversed[0] == negated {
                Dimension::Parameter(bind("width"))
            } else {
                Dimension::Negated(bind("width"))
            };
            assert_eq!(
                offset_relation(&constraints, "mixed"),
                SketchRelation::Offset(SketchOffset {
                    pairs: vec![[eid("a"), eid("c")]],
                    distance,
                })
            );
            let other_distance = if reversed[1] == negated {
                Dimension::Parameter(bind("width"))
            } else {
                Dimension::Negated(bind("width"))
            };
            assert_eq!(
                parts[1].relation,
                SketchRelation::Offset(SketchOffset {
                    pairs: vec![[eid("b"), eid("d")]],
                    distance: other_distance,
                })
            );
            assert_ne!(parts[0].id, parts[1].id);
            assert!(!names(
                &losses,
                F3dLossCode::DesignSketchRelationNative,
                &constraint("mixed")
            ));
            assert!(!names(
                &losses,
                F3dLossCode::DesignSketchDimensionUnbound,
                &constraint("mixed")
            ));
        }
    }
}

#[test]
fn a_mixed_direction_offset_without_a_parameter_keeps_both_signed_distances() {
    let (constraints, _) = offsets(vec![("mixed", [false, true], None)]);
    let parts = constraints
        .iter()
        .filter(|constraint| matches!(constraint.relation, SketchRelation::Offset(_)))
        .collect::<Vec<_>>();
    assert_eq!(parts.len(), 2);
    for (constraint, pair, distance) in [
        (parts[0], [eid("a"), eid("c")], 2.0),
        (parts[1], [eid("b"), eid("d")], -2.0),
    ] {
        assert_eq!(
            constraint.relation,
            SketchRelation::Offset(SketchOffset {
                pairs: vec![pair],
                distance: Dimension::Literal(Length::new(distance).unwrap()),
            })
        );
    }
}

#[test]
fn a_fixed_constraint_states_the_fixed_relation_of_its_entity() {
    let mut model = model();
    model.constraints = vec![related(
        "fixed",
        SketchConstraintDefinition::Fixed {
            entity: eid("line"),
        },
    )];
    let mut losses = Vec::new();
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = Sketches::default();
    project(
        &scope(&model, &BTreeSet::new(), &[]),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    let [fixed] = out.constraints.as_slice() else {
        panic!("one relation: {:#?}", out.constraints);
    };
    assert_eq!(fixed.id.as_str(), constraint("fixed"));
    assert!(
        matches!(&fixed.relation, SketchRelation::Fixed { of: Operand::Entity(of) } if *of == eid("line")),
        "{:#?}",
        fixed.relation
    );
}

#[test]
fn a_polygon_states_the_lines_that_join_its_vertices_as_edges_around_its_center() {
    let mut model = model();
    let corners = [
        ("q0", 0.0, 50.0),
        ("q1", 10.0, 50.0),
        ("q2", 10.0, 60.0),
        ("q3", 0.0, 60.0),
    ];
    for (key, u, v) in corners {
        model
            .entities
            .push(drawn(key, SketchGeometry::point(Point2::new(u, v))));
    }
    model
        .entities
        .push(drawn("q", SketchGeometry::point(Point2::new(5.0, 55.0))));
    let corner = |key: &str| {
        let (_, u, v) = corners.iter().find(|(name, ..)| *name == key).unwrap();
        Point2::new(*u, *v)
    };
    for (key, start, end) in [
        ("e0", "q0", "q1"),
        ("e1", "q2", "q1"),
        ("e2", "q2", "q3"),
        ("e3", "q3", "q0"),
    ] {
        model
            .entities
            .push(drawn(key, SketchGeometry::line(corner(start), corner(end))));
    }
    model.entities.push(drawn(
        "spoke",
        SketchGeometry::line(corner("q0"), Point2::new(5.0, 55.0)),
    ));
    let polygon = |members: &[&str]| SketchConstraintDefinition::Polygon {
        entities: members.iter().map(|key| eid(key)).collect(),
    };
    model
        .constraints
        .push(related("square", polygon(&["q0", "q1", "q2", "q3", "q"])));
    model
        .constraints
        .push(related("open", polygon(&["q0", "q1", "q3", "q2", "q"])));
    model
        .constraints
        .push(related("led", polygon(&["q", "q0", "q1", "q2", "q3"])));
    model
        .constraints
        .push(related("short", polygon(&["q0", "q1", "q"])));
    model
        .constraints
        .push(related("centerless", polygon(&["q0", "q1", "q2", "q3"])));
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = Sketches::default();
    let mut losses = Vec::new();
    project(
        &scope(&model, &BTreeSet::new(), &[]),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    let relation = |key: &str| {
        &out.constraints
            .iter()
            .find(|candidate| candidate.id.as_str() == constraint(key))
            .unwrap()
            .relation
    };
    assert_eq!(
        relation("square"),
        &SketchRelation::Polygon(SketchPolygon {
            center: eid("q"),
            edges: ["e0", "e1", "e2", "e3"].map(eid).to_vec(),
            circle: None,
            inscribed: None,
        })
    );
    assert_eq!(relation("led"), relation("square"));
    for key in ["open", "short", "centerless"] {
        assert!(
            matches!(relation(key), SketchRelation::Native { kind, .. } if kind.as_str() == "f3d:polygon"),
            "{key}: {:#?}",
            relation(key)
        );
    }
    assert!(!names(
        &losses,
        F3dLossCode::DesignSketchRelationNative,
        &constraint("square")
    ));
}

#[test]
fn a_repeated_diameter_measures_its_first_circle_and_equals_its_circles() {
    let mut model = model();
    model.entities.push(drawn(
        "twin",
        SketchGeometry::circle(Point2::new(45.0, 10.0), Length::new(5.0).unwrap()),
    ));
    model.constraints.push(related(
        "repeated",
        SketchConstraintDefinition::RepeatedDiameter {
            entities: vec![eid("circle"), eid("twin")],
            parameter: bind("width"),
        },
    ));
    let parameters = in_scope(&["width"]);
    let parameters = parameters.iter().collect::<Vec<_>>();
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = Sketches::default();
    let mut losses = Vec::new();
    project(
        &scope(&model, &BTreeSet::new(), &parameters),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    let relation = |id: &str| {
        &out.constraints
            .iter()
            .find(|candidate| candidate.id.as_str() == id)
            .unwrap()
            .relation
    };
    assert_eq!(
        relation(&constraint("repeated")),
        &SketchRelation::Radial {
            of: eid("circle"),
            measure: RadialMeasure::Diameter,
            value: Dimension::Parameter(bind("width")),
        }
    );
    assert_eq!(
        relation(&format!("{}/equal", constraint("repeated"))),
        &SketchRelation::Equal {
            members: vec![Operand::Entity(eid("circle")), Operand::Entity(eid("twin"))],
        }
    );
    for code in [
        F3dLossCode::DesignSketchRelationNative,
        F3dLossCode::DesignSketchDimensionUnbound,
    ] {
        assert!(
            !names(&losses, code, &constraint("repeated")),
            "{losses:#?}"
        );
    }
}

#[test]
fn a_reference_dimension_on_several_circles_states_no_equality() {
    let mut model = model();
    model.entities.push(drawn(
        "twin",
        SketchGeometry::circle(Point2::new(45.0, 10.0), Length::new(5.0).unwrap()),
    ));
    model.constraints = vec![SketchConstraint {
        driving: Some(false),
        ..related(
            "repeated",
            SketchConstraintDefinition::RepeatedRadius {
                entities: vec![eid("circle"), eid("twin")],
                parameter: bind("gap"),
            },
        )
    }];
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = Sketches::default();
    let mut losses = Vec::new();
    project(
        &scope(&model, &BTreeSet::new(), &[]),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    let [repeated] = out.constraints.as_slice() else {
        panic!("one relation: {:#?}", out.constraints);
    };
    assert_eq!(
        repeated.relation,
        SketchRelation::Native {
            kind: cadmpeg_core::nonblank_literal!("f3d:repeated_radius"),
            operands: vec![Operand::Entity(eid("circle")), Operand::Entity(eid("twin"))],
            values: vec![ScalarDimension::Length(Dimension::Parameter(bind("gap")))],
        }
    );
    let [minted] = out.parameters.as_slice() else {
        panic!("one minted parameter: {:#?}", out.parameters);
    };
    assert_eq!(minted.id, bind("gap"));
    assert_eq!(minted.definition, ParameterDefinition::Driven);
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchRelationNative,
        &constraint("repeated")
    ));
}

#[test]
fn an_angle_to_an_axis_measures_from_the_axis_and_a_repeated_length_stays_native() {
    let mut model = model();
    model.entities.push(drawn("twin", line_to(30.0)));
    model.constraints = vec![
        related(
            "tilt",
            SketchConstraintDefinition::AngleToAxis {
                entity: eid("line"),
                axis: SketchAxis::Vertical,
                parameter: bind("tilt"),
            },
        ),
        related(
            "repeated",
            SketchConstraintDefinition::RepeatedLength {
                entities: vec![eid("line"), eid("twin")],
                parameter: bind("width"),
            },
        ),
    ];
    let angle = std::f64::consts::FRAC_PI_2;
    let tilt = super::super::super::tests::parameter("tilt", Some(OWNER), "90 deg", "deg", angle);
    let stated = stated().into_iter().chain([tilt]).collect::<Vec<_>>();
    let parameters = in_scope_of(&stated, &["width", "tilt"]);
    let parameters = parameters.iter().collect::<Vec<_>>();
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = Sketches::default();
    project(
        &scope(&model, &BTreeSet::new(), &parameters),
        &mut features,
        &mut out,
        &mut Vec::new(),
    )
    .expect("the session admits the evaluation");
    let line = |key: &str| Operand::Entity(eid(key));
    assert_eq!(
        out.constraints
            .iter()
            .map(|held| (held.id.as_str(), &held.relation))
            .collect::<Vec<_>>(),
        [
            (
                constraint("tilt").as_str(),
                &SketchRelation::Angle {
                    between: AngleOperands::Between([
                        Operand::Frame(PrincipalEntity::YAxis),
                        line("line"),
                    ]),
                    sector: None,
                    value: Dimension::Parameter(bind("tilt")),
                }
            ),
            (
                constraint("repeated").as_str(),
                &SketchRelation::Native {
                    kind: cadmpeg_core::nonblank_literal!("f3d:repeated_length"),
                    operands: vec![line("line"), line("twin")],
                    values: vec![ScalarDimension::Length(Dimension::Parameter(bind("width")))],
                }
            ),
        ]
    );
}

#[test]
fn a_native_dimension_binds_its_parameter_and_a_reference_dimension_binds_a_driven_one() {
    let mut model = model();
    model.constraints.push(related(
        "native",
        SketchConstraintDefinition::Native {
            native_kind: cadmpeg_core::nonblank_literal!("Linear Dimension"),
            native_state: Some(5),
            native_properties: BTreeMap::new(),
            entities: vec![eid("line")],
            parameter: Some(bind("width")),
            operands: Vec::new(),
        },
    ));
    model.constraints.push(SketchConstraint {
        driving: Some(false),
        ..related(
            "gap",
            SketchConstraintDefinition::Distance {
                entities: vec![eid("p0"), eid("p1")],
                parameter: bind("gap"),
            },
        )
    });
    let parameters = in_scope(&["width"]);
    let parameters = parameters.iter().collect::<Vec<_>>();
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = Sketches::default();
    let mut losses = Vec::new();
    project(
        &scope(&model, &BTreeSet::new(), &parameters),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    let relation = |key: &str| {
        &out.constraints
            .iter()
            .find(|candidate| candidate.id.as_str() == constraint(key))
            .unwrap()
            .relation
    };
    let width = ParameterId::mint(parameter_id("width")).unwrap();
    let SketchRelation::Native { kind, values, .. } = relation("native") else {
        panic!("a native dimension: {:#?}", relation("native"));
    };
    assert_eq!(kind.as_str(), "f3d:Linear Dimension");
    assert_eq!(
        values,
        &vec![ScalarDimension::Length(Dimension::Parameter(width))]
    );
    assert!(!names(
        &losses,
        F3dLossCode::DesignSketchDimensionUnbound,
        &constraint("native")
    ));
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchRelationNative,
        &constraint("native")
    ));
    let native = out
        .constraints
        .iter()
        .find(|candidate| candidate.id.as_str() == constraint("native"))
        .unwrap();
    assert_eq!(
        native
            .native_options
            .iter()
            .map(|(name, value)| (name.as_str(), value.clone()))
            .collect::<Vec<_>>(),
        [(
            "f3d:native_state",
            cadmpeg_ir::design::options::NativeOption::Integer(Dimension::Literal(5))
        )]
    );

    let gap = ParameterId::mint(parameter_id("gap")).unwrap();
    let SketchRelation::Distance { value, .. } = relation("gap") else {
        panic!("a distance: {:#?}", relation("gap"));
    };
    assert_eq!(value, &Dimension::Parameter(gap.clone()));
    let [minted] = out.parameters.as_slice() else {
        panic!("one minted parameter: {:#?}", out.parameters);
    };
    assert_eq!(minted.id, gap);
    assert_eq!(minted.definition, ParameterDefinition::Driven);
    assert_eq!(
        minted
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("gap")
    );
    assert_eq!(
        minted.owner,
        Some(ParameterOwner::Feature(FeatureId::mint(OWNER).unwrap()))
    );
    assert!(matches!(
        minted.value,
        Some(ParameterValue::Number(value)) if value.get() == 7.0
    ));
    assert!(!names(
        &losses,
        F3dLossCode::DesignSketchDimensionUnbound,
        &constraint("gap")
    ));
}

#[test]
fn a_curvature_relation_names_both_curves() {
    let (mut model, incidence) = stored_points_model([&[], &[]]);
    model.constraints = vec![related(
        "curvature",
        SketchConstraintDefinition::Curvature {
            first: eid("arc"),
            second: eid("circle"),
        },
    )];
    let (out, _) = restated(&model, &incidence);
    let [relation] = out.constraints.as_slice() else {
        panic!("expected one curvature relation");
    };
    assert!(matches!(
        &relation.relation,
        SketchRelation::Curvature { a: Operand::Entity(a), b: Operand::Entity(b), contact: None }
            if a.as_str() == entity("arc") && b.as_str() == entity("circle")
    ));
}

#[test]
fn a_group_of_curves_states_its_members() {
    let mut model = model();
    model.constraints = vec![related(
        "group",
        SketchConstraintDefinition::SplineGroup {
            entities: vec![eid("line"), eid("circle")],
        },
    )];
    let (out, _) = restated(&model, &NO_INCIDENCE);
    let [group] = out.constraints.as_slice() else {
        panic!("one relation: {:#?}", out.constraints);
    };
    assert!(matches!(
        &group.relation,
        SketchRelation::Native { kind, operands, .. } if kind.as_str() == "f3d:spline_group"
            && *operands == [Operand::Entity(eid("line")), Operand::Entity(eid("circle"))]
    ));
}
