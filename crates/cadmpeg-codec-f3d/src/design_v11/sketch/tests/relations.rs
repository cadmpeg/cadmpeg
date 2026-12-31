//! The sketch relations that a constraint record states, and the dimensions they bind.

use super::super::{project, Sketches};
use super::*;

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
        ..SketchOffset::new(distance)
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
                    ..SketchOffset::new(distance)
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
                    ..SketchOffset::new(other_distance)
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
            edges: ["e0", "e1", "e2", "e3"].map(eid).to_vec(),
            ..SketchPolygon::new(eid("q"))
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
fn an_angle_keeps_the_sector_of_its_frame() {
    use crate::design::sketches::AngleSweep;
    use cadmpeg_ir::design::ops::sketch::AngleSector;

    let angle = std::f64::consts::FRAC_PI_3;
    let tilt = super::super::super::tests::parameter("tilt", Some(OWNER), "60 deg", "deg", angle);
    let stated = stated().into_iter().chain([tilt]).collect::<Vec<_>>();
    let parameters = in_scope_of(&stated, &["tilt"]);
    let parameters = parameters.iter().collect::<Vec<_>>();
    let sector_of = |sweep: Option<AngleSweep>| {
        let mut model = model();
        model.entities.push(drawn("twin", line_to(30.0)));
        model.constraints = vec![related(
            "tilt",
            SketchConstraintDefinition::Angle {
                first: eid("line"),
                second: eid("twin"),
                sweep,
                parameter: bind("tilt"),
            },
        )];
        let mut features = [unresolved_sketch(OWNER)];
        let mut out = Sketches::default();
        project(
            &scope(&model, &BTreeSet::new(), &parameters),
            &mut features,
            &mut out,
            &mut Vec::new(),
        )
        .expect("the session admits the evaluation");
        match out.constraints.as_slice() {
            [Stated {
                relation: SketchRelation::Angle { sector, .. },
                ..
            }] => sector.clone(),
            other => panic!("one angle: {other:#?}"),
        }
    };
    assert_eq!(sector_of(None), None);
    for (second_reversed, clockwise) in [(false, false), (false, true), (true, false), (true, true)]
    {
        assert_eq!(
            sector_of(Some(AngleSweep {
                second_reversed,
                clockwise,
            })),
            Some(AngleSector::Directed {
                second_reversed,
                clockwise,
            })
        );
    }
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

fn origin_midpoints(lines: &[(&str, [f64; 4])], held: &[&str]) -> (Sketches, Vec<LossNote>) {
    let mut model = model();
    model.entities = vec![recorded(point("origin", 0.0), "point#1")];
    model.constraints.clear();
    for (key, [from_u, from_v, to_u, to_v]) in lines {
        let line = SketchGeometry::line(Point2::new(*from_u, *from_v), Point2::new(*to_u, *to_v));
        model.entities.push(drawn(key, line));
    }
    for key in held {
        model.entities.push(point(key, 0.0));
        model.constraints.push(related(
            &format!("on_{key}"),
            SketchConstraintDefinition::Coincident {
                entities: vec![eid(key), eid("origin")],
            },
        ));
    }
    for (key, _) in lines {
        model.constraints.push(related(
            &format!("middle_{key}"),
            SketchConstraintDefinition::Midpoint {
                point: at("origin"),
                entity: eid(key),
            },
        ));
    }
    let record = format!("{STREAM}:sketch-point#1");
    let no_curves: &[u32] = &[];
    let incidence = super::super::Incidence::new(Vec::new(), [(record.as_str(), no_curves, true)]);
    restated(&model, &incidence)
}

fn origin_midpoint_of(point: &str, line: &str) -> SketchRelation<Planar> {
    SketchRelation::Midpoint {
        point: eid(point),
        of: Operand::Entity(eid(line)),
    }
}

fn entity_ids(out: &Sketches) -> Vec<&str> {
    out.entities
        .iter()
        .map(|candidate| candidate.id.as_str())
        .collect()
}

#[test]
fn lines_with_their_middle_at_the_origin_share_one_minted_point_held_there() {
    let (out, losses) = origin_midpoints(
        &[
            ("first", [-3.0, -4.0, 3.0, 4.0]),
            ("second", [5.0, 0.0, -5.0, 0.0]),
        ],
        &[],
    );
    assert_eq!(
        entity_ids(&out),
        [entity("first"), entity("second"), entity("origin:point")]
    );
    let minted = &out.entities[2];
    let EntityDefinition::Free(cadmpeg_ir::design::ops::sketch::PlanarCurve::Point(position)) =
        &minted.definition
    else {
        panic!("a free point: {minted:#?}");
    };
    assert_eq!(position.get(), Point2::new(0.0, 0.0));
    assert!(minted.roles.is_empty());
    assert_eq!(
        out.constraints
            .iter()
            .map(|candidate| candidate.relation.clone())
            .collect::<Vec<_>>(),
        [
            origin_midpoint_of("origin:point", "first"),
            SketchRelation::Coincident {
                a: Operand::Entity(eid("origin:point")),
                b: Operand::Frame(cadmpeg_ir::design::selection::PrincipalEntity::Origin),
            },
            origin_midpoint_of("origin:point", "second"),
        ]
    );
    assert_eq!(
        out.constraints[0].id.as_str(),
        constraint("middle_first").as_str()
    );
    assert!(losses.is_empty(), "{losses:#?}");
}

#[test]
fn the_one_point_that_a_coincidence_holds_at_the_origin_states_the_middle_of_a_line() {
    let line = ("line", [-3.0, -4.0, 3.0, 4.0]);
    let (out, losses) = origin_midpoints(&[line], &["held"]);
    assert_eq!(entity_ids(&out), [entity("line"), entity("held")]);
    assert_eq!(out.constraints.len(), 2);
    assert_eq!(
        offset_relation(&out.constraints, "middle_line"),
        origin_midpoint_of("held", "line")
    );
    assert!(losses.is_empty(), "{losses:#?}");
}

#[test]
fn two_points_held_at_the_origin_leave_the_middle_of_a_line_to_a_minted_point() {
    let line = ("line", [-3.0, -4.0, 3.0, 4.0]);
    let (out, _) = origin_midpoints(&[line], &["held", "other"]);
    assert_eq!(
        entity_ids(&out),
        [
            entity("line"),
            entity("held"),
            entity("other"),
            entity("origin:point")
        ]
    );
    assert_eq!(
        offset_relation(&out.constraints, "middle_line"),
        origin_midpoint_of("origin:point", "line")
    );
}

#[test]
fn a_line_with_its_middle_away_from_the_origin_keeps_its_native_midpoint() {
    let (out, losses) = origin_midpoints(&[("line", [-3.0, -4.0, 3.0, 4.5])], &[]);
    assert_eq!(entity_ids(&out), [entity("line")]);
    let [middle] = out.constraints.as_slice() else {
        panic!("one relation: {:#?}", out.constraints);
    };
    assert_eq!(
        middle.relation,
        SketchRelation::Native {
            kind: cadmpeg_core::nonblank_literal!("f3d:midpoint"),
            operands: vec![
                Operand::Frame(cadmpeg_ir::design::selection::PrincipalEntity::Origin),
                Operand::Entity(eid("line")),
            ],
            values: Vec::new(),
        }
    );
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchRelationNative,
        &constraint("middle_line")
    ));
}

#[test]
fn a_reference_dimension_without_a_stored_value_is_charged_once() {
    for spatial in [false, true] {
        for (key, charged) in [("gap", false), ("absent", true)] {
            let (mut model, incidence) = if spatial {
                spatial_length(Some(false))
            } else {
                let mut model = model();
                model.constraints = vec![SketchConstraint {
                    driving: Some(false),
                    ..related(
                        "measured",
                        SketchConstraintDefinition::Distance {
                            entities: vec![eid("p0"), eid("p1")],
                            parameter: bind(key),
                        },
                    )
                }];
                (model, super::super::Incidence::default())
            };
            if spatial {
                let [constraint] = model.spatial_constraints.as_mut_slice() else {
                    panic!("one dimension")
                };
                let SpatialSketchConstraintDefinition::LineLength { parameter, .. } =
                    &mut constraint.definition
                else {
                    panic!("a line length")
                };
                *parameter = bind(key);
            }
            let (out, losses) = restated(&model, &incidence);
            let [minted] = out.parameters.as_slice() else {
                panic!("one driven parameter")
            };
            assert_eq!(minted.id, bind(key));
            assert_eq!(minted.value.is_none(), charged);
            assert_eq!(
                losses
                    .iter()
                    .filter(|loss| loss.code == F3dLossCode::DesignSketchDimensionUnbound.kind())
                    .count(),
                usize::from(charged)
            );
        }
    }
}

#[test]
fn a_native_spatial_dimension_binds_its_design_quantity_or_is_unbound() {
    let (mut model, incidence) = spatial_length(None);
    let [dimension] = model.spatial_constraints.as_mut_slice() else {
        panic!("one dimension")
    };
    dimension.definition = SpatialSketchConstraintDefinition::Native {
        native_kind: cadmpeg_core::nonblank_literal!("dimension"),
        native_state: None,
        parameter: Some(bind("absent")),
        operands: Vec::new(),
    };
    let mut stored = length("absent", 7.0);
    let crate::design::parameters::Value::Number { unit, .. } = &mut stored.value else {
        panic!("a scalar")
    };
    *unit = Some("custom".to_owned());
    let mut parameters = in_scope(&["width"]);
    parameters.first_mut().unwrap().id = bind("absent");
    let held = parameters.iter().collect::<Vec<_>>();
    for bound in [true, false] {
        let unordered = BTreeSet::new();
        let mut scope = scope_with(
            &model,
            &incidence,
            &unordered,
            if bound { &held } else { &[] },
        );
        let places = HashMap::new();
        let records = super::super::Records::new(
            &model,
            std::slice::from_ref(&stored),
            &places,
            &mut Vec::new(),
        );
        scope.records = &records;
        let mut features = [unresolved_sketch(OWNER)];
        let mut out = Sketches::default();
        let mut losses = Vec::new();
        project(&scope, &mut features, &mut out, &mut losses).unwrap();
        let [stated] = out.spatial_constraints.as_slice() else {
            panic!("one relation")
        };
        assert_eq!(stated.id.as_str(), constraint("length"));
        let SketchRelation::Native { values, .. } = &stated.relation else {
            panic!("a native dimension")
        };
        let expected = if bound {
            vec![ScalarDimension::Length(Dimension::Parameter(bind(
                "absent",
            )))]
        } else {
            Vec::new()
        };
        assert_eq!(values, &expected);
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::DesignSketchDimensionUnbound.kind())
                .count(),
            usize::from(!bound)
        );
    }
}
