//! The points and loci that the sketch entities and relations of a design name.

use super::super::{project, Incidence, Sketches};
use super::*;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;

#[test]
fn a_relation_on_a_line_end_names_a_point_minted_there() {
    let mut model = model();
    model.entities[2].geometry = line_to(40.0).unwrap();
    model.constraints.push(related(
        "on",
        coincident(SketchLocus::End(eid("line")), "circle"),
    ));
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = Sketches::default();
    project(
        &scope(&model, &BTreeSet::new(), &[]),
        &mut features,
        &mut out,
        &mut Vec::new(),
    )
    .expect("the session admits the evaluation");
    let end = format!("{}:end", entity("line"));
    let point = out
        .entities
        .iter()
        .find(|candidate| candidate.id.as_str() == end)
        .unwrap();
    assert_eq!(
        point.roles,
        vec![EntityRole {
            of: cadmpeg_ir::design::ids::SketchEntityId::mint(entity("line")).unwrap(),
            role: DefiningRole::End,
        }]
    );
    let on = out
        .constraints
        .iter()
        .find(|candidate| candidate.id.as_str() == constraint("on"))
        .unwrap();
    assert!(
        matches!(&on.relation, SketchRelation::Coincident {
            a: Operand::Entity(a), ..
        } if a.as_str() == end),
        "{:#?}",
        on.relation
    );
}

#[test]
fn a_clockwise_arc_is_stated_counterclockwise_and_its_ends_change_roles() {
    let mut model = model();
    let arc = SketchGeometry::arc(
        Point2::new(0.0, 0.0),
        Length::new(40.0).unwrap(),
        Angle::new(0.0).unwrap(),
        Angle::new(-1.5).unwrap(),
    );
    model.entities.push(drawn("arc", arc));
    model.constraints.push(related(
        "on",
        coincident(SketchLocus::Start(eid("arc")), "circle"),
    ));
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = Sketches::default();
    project(
        &scope(&model, &BTreeSet::new(), &[]),
        &mut features,
        &mut out,
        &mut Vec::new(),
    )
    .expect("the session admits the evaluation");
    let named = |id: String| {
        out.entities
            .iter()
            .find(|candidate| candidate.id.as_str() == id)
            .unwrap()
    };
    let EntityDefinition::Free(PlanarCurve::Arc { start, end, .. }) =
        &named(entity("arc")).definition
    else {
        panic!("a free arc");
    };
    assert_eq!([start.get(), end.get()], [-1.5, 0.0]);
    let point = named(format!("{}:start", entity("arc")));
    let EntityDefinition::Free(PlanarCurve::Point(position)) = &point.definition else {
        panic!("a point");
    };
    assert_eq!(position.get(), Point2::new(40.0, 0.0));
    assert_eq!(point.roles, vec![role("arc", DefiningRole::End)]);
}

#[test]
fn a_relation_on_the_start_of_a_circle_states_the_circle_and_is_charged() {
    let mut model = model();
    model.constraints.push(related(
        "on",
        coincident(SketchLocus::Start(eid("circle")), "line"),
    ));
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
    assert!(
        out.constraints
            .iter()
            .any(|candidate| candidate.id.as_str() == constraint("on")),
        "{:#?}",
        out.constraints
    );
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchLocusUnplaced,
        &constraint("on")
    ));
}

#[test]
fn a_line_with_stored_end_points_and_an_arc_with_a_stored_center_name_those_points() {
    let (model, incidence) = stored_points_model([&[10, 11], &[10, 11]]);
    let (out, losses) = restated(&model, &incidence);
    let id = |key: &str| eid(key);
    let roles = |key: &str| roles_of(&out, key);
    assert_eq!(
        roles("p0"),
        vec![
            role("arc", DefiningRole::Center),
            role("line", DefiningRole::Start)
        ]
    );
    assert_eq!(
        roles("p1"),
        vec![
            role("arc", DefiningRole::Start),
            role("line", DefiningRole::End)
        ]
    );
    assert!(roles("stray").is_empty());
    assert_eq!(
        out.entities.len(),
        8,
        "only the text anchor is minted: {:#?}",
        out.entities
    );
    let named = |key: &str| {
        let relation = &out
            .constraints
            .iter()
            .find(|candidate| candidate.id.as_str() == constraint(key))
            .unwrap()
            .relation;
        match relation {
            SketchRelation::Coincident {
                a: Operand::Entity(a),
                ..
            } => a.clone(),
            _ => panic!("a coincidence: {relation:#?}"),
        }
    };
    assert_eq!(named("end"), id("p1"));
    assert_eq!(named("center"), id("p0"));
    assert!(!names(
        &losses,
        F3dLossCode::DesignSketchLocusUnplaced,
        &constraint("center")
    ));
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::DesignSketchLocusAmbiguous.kind()));
    assert!(out
        .constraints
        .iter()
        .all(|candidate| candidate.id.as_str() != constraint("same")));
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchRelationSinglePoint,
        &constraint("same")
    ));
}

#[test]
fn a_point_that_names_no_curve_holds_the_end_no_point_names() {
    let (model, incidence) = stored_points_model([&[10], &[]]);
    let (out, losses) = restated(&model, &incidence);
    assert_eq!(
        roles_of(&out, "p0"),
        vec![role("line", DefiningRole::Start)]
    );
    assert_eq!(
        roles_of(&out, "p1"),
        vec![
            role("arc", DefiningRole::Start),
            role("line", DefiningRole::End)
        ]
    );
    assert_eq!(
        roles_of(&out, "stray"),
        vec![role("arc", DefiningRole::Center)]
    );
    assert_eq!(
        out.entities.len(),
        8,
        "only the text anchor is minted: {:#?}",
        out.entities
    );
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::DesignSketchLocusAmbiguous.kind()));
}

#[test]
fn two_points_that_name_no_curve_at_a_center_leave_it_to_a_minted_point_with_a_loss() {
    let (model, _) = stored_points_model([&[], &[]]);
    let (out, losses) = restated(&model, &NO_INCIDENCE);
    assert!(losses.iter().any(|loss| {
        loss.code == F3dLossCode::DesignSketchLocusAmbiguous.kind()
            && loss
                .message
                .contains(&format!("center of sketch curve {}", entity("arc")))
            && loss.message.contains(&entity("p0"))
            && loss.message.contains(&entity("stray"))
    }));
    let center = format!("{}:center", entity("arc"));
    assert!(
        out.entities
            .iter()
            .any(|candidate| candidate.id.as_str() == center),
        "{:#?}",
        out.entities
    );
}

#[test]
fn the_stored_sketch_origin_is_the_frame_origin_and_no_entity() {
    let (mut model, _) = stored_points_model([&[10, 11], &[10, 11]]);
    let record = |index| Some(format!("{STREAM}:sketch-point#{index}"));
    model.constraints.extend([
        related(
            "on_origin",
            SketchConstraintDefinition::Coincident {
                entities: vec![eid("p1"), eid("stray")],
            },
        ),
        related(
            "from_origin",
            SketchConstraintDefinition::HorizontalDistance {
                first: at("stray"),
                second: at("p1"),
                parameter: bind("width"),
            },
        ),
        related(
            "native",
            native(
                "Bind",
                &[],
                vec![
                    native_operand("point", "member", Some(3), record(3)),
                    native_operand("point", "member", Some(2), record(2)),
                ],
            ),
        ),
        related(
            "horizontal_pair",
            SketchConstraintDefinition::SameCoordinate {
                first: at("stray"),
                second: at("p1"),
                axis: SketchAxis::Horizontal,
            },
        ),
        related(
            "vertical_pair",
            SketchConstraintDefinition::SameCoordinate {
                first: at("p0"),
                second: at("stray"),
                axis: SketchAxis::Vertical,
            },
        ),
    ]);
    let curves = [10, 11].map(|index| (format!("{STREAM}:sketch-curve#{index}"), index));
    let points = [1, 2, 3].map(|index| format!("{STREAM}:sketch-point#{index}"));
    let incidence = Incidence::new(
        curves.iter().map(|(id, index)| (id.as_str(), *index)),
        points
            .iter()
            .map(String::as_str)
            .zip([
                (&[10, 11][..], false),
                (&[10, 11][..], false),
                (&[][..], true),
            ])
            .map(|(point, (incident, origin))| (point, incident, origin)),
    );
    let (out, _) = restated(&model, &incidence);
    assert!(
        out.entities
            .iter()
            .all(|candidate| candidate.id.as_str() != entity("stray")),
        "{:#?}",
        out.entities
    );
    let relation = |key: &str| {
        &out.constraints
            .iter()
            .find(|candidate| candidate.id.as_str() == constraint(key))
            .unwrap()
            .relation
    };
    let origin = Operand::Frame(cadmpeg_ir::design::selection::PrincipalEntity::Origin);
    let p1 = Operand::Entity(cadmpeg_ir::design::ids::SketchEntityId::mint(entity("p1")).unwrap());
    assert!(
        matches!(relation("on_origin"), SketchRelation::Coincident { a, b } if *a == p1 && *b == origin),
        "{:#?}",
        relation("on_origin")
    );
    assert!(
        matches!(relation("from_origin"), SketchRelation::Distance { a, b, along: Some(DistanceAxis::Horizontal), .. }
            if *a == origin && *b == p1),
        "{:#?}",
        relation("from_origin")
    );
    assert!(matches!(
        relation("horizontal_pair"),
        SketchRelation::Horizontal { a, b: Some(b) } if *a == origin && *b == p1
    ));
    assert!(matches!(
        relation("vertical_pair"),
        SketchRelation::Vertical { a: Operand::Entity(a), b: Some(b) }
            if a.as_str() == entity("p0") && *b == origin
    ));
    assert!(
        matches!(relation("native"), SketchRelation::Native { operands, .. } if *operands == [origin, p1]),
        "{:#?}",
        relation("native")
    );
}

#[test]
fn a_native_relation_states_each_operand_its_record_holds() {
    let mut model = model();
    model.entities[1] = recorded(model.entities[1].clone(), "point#2");
    let record = |record| Some(format!("{STREAM}:sketch-{record}"));
    model.constraints.push(related(
        "native",
        native(
            "Bind",
            &["p1", "line"],
            vec![
                native_operand("point", "member", Some(2), record("point#2")),
                native_operand("point", "member", Some(2), record("point#2")),
                native_operand("curve", "auxiliary", Some(40), record("curve#40")),
                native_operand("record", "return", Some(41), None),
                native_operand("null_locus", "return", None, None),
            ],
        ),
    ));
    let (out, _) = restated(&model, &NO_INCIDENCE);
    let native = out
        .constraints
        .iter()
        .find(|candidate| candidate.id.as_str() == constraint("native"))
        .unwrap();
    let SketchRelation::Native { operands, .. } = &native.relation else {
        panic!("a native relation: {:#?}", native.relation);
    };
    let entity_operand = |key: &str| Operand::Entity(eid(key));
    let picked = |operand: &Operand<cadmpeg_ir::design::ops::sketch::Planar>| {
        let Operand::Model(selection) = operand else {
            return None;
        };
        assert_eq!(selection.at, Anchor::Input);
        let cadmpeg_ir::design::selection::Picks::Named(picks) = &selection.picks else {
            return None;
        };
        let [pick] = picks.as_slice() else {
            return None;
        };
        assert_eq!(
            pick.target,
            cadmpeg_ir::design::selection::PickTarget::Native { within: None }
        );
        pick.native.as_ref().map(|name| name.value.clone())
    };
    let text = |value: String| {
        Some(NativeNameValue::Text(
            cadmpeg_core::text::NonBlankString::new(value).unwrap(),
        ))
    };
    assert_eq!(operands.len(), 6, "{operands:#?}");
    assert_eq!(operands[0], entity_operand("p1"));
    assert_eq!(operands[1], entity_operand("p1"));
    assert_eq!(
        picked(&operands[2]),
        text(format!("{STREAM}:sketch-curve#40"))
    );
    assert_eq!(
        picked(&operands[3]),
        Some(NativeNameValue::Integers(vec![41]))
    );
    assert_eq!(picked(&operands[4]), text("null_locus".to_owned()));
    assert_eq!(operands[5], entity_operand("line"));
    let option = |name: &str| {
        native
            .native_options
            .iter()
            .find(|(key, _)| key.as_str() == format!("f3d:{name}"))
            .map(|(_, value)| value.clone())
    };
    let text_option = |value: &str| {
        Some(cadmpeg_ir::design::options::NativeOption::Text(
            Dimension::Literal(cadmpeg_core::text::NonBlankString::new(value).unwrap()),
        ))
    };
    assert_eq!(option("operand.2.kind"), text_option("curve"));
    assert_eq!(option("operand.2.field"), text_option("auxiliary"));
    assert_eq!(
        option("operand.3.index"),
        Some(cadmpeg_ir::design::options::NativeOption::Integer(
            Dimension::Literal(41)
        ))
    );
    assert_eq!(option("operand.4.field"), text_option("return"));
    assert_eq!(option("operand.4.index"), None);
}

#[test]
fn the_design_point_keeps_the_stored_flag_lanes() {
    use crate::records::sketch_geometry::SketchPoint;

    let (model, _) = stored_points_model([&[], &[]]);
    let point: SketchPoint = json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:sketch-point#2"), "record_index": 2,
        "owner_reference": 20, "class_tag": "000",
        "byte_offset": 0, "coordinate_offset": 1,
        "record_form": {"kind": "version11", "padded_paired_reference": false},
        "flags": "0100000100000000",
        "persistent_id": 4, "paired_reference": 4,
        "coordinates": {"u": 30.0, "v": 0.0}, "depth": 0.0,
        "closure": {"selector": 0, "state": 0}, "companion": {"incident_curves": []}
    }))
    .unwrap();
    let incidence = Incidence::from_records(&[], std::slice::from_ref(&point));
    let (out, _) = restated(&model, &incidence);
    let point = out
        .entities
        .iter()
        .find(|point| point.id.as_str() == entity("p1"))
        .unwrap();
    assert_eq!(
        point
            .native_options
            .get(&cadmpeg_ir::codec_name!("f3d:point_flags")),
        Some(&cadmpeg_ir::design::options::NativeOption::Text(
            Dimension::Literal(cadmpeg_core::nonblank_literal!("0100000100000000"))
        ))
    );
}

#[test]
fn a_relation_on_an_ellipse_center_names_a_point_minted_there() {
    let mut model = model();
    model.entities[3].geometry =
        SketchGeometry::Curve(cadmpeg_ir::design::ops::sketch::PlanarCurve::Ellipse {
            center: cadmpeg_ir::units::FinitePoint2::new(Point2::new(15.0, 10.0)).unwrap(),
            major: UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [5.0, 3.0]
                .map(|radius| cadmpeg_ir::scalar::PositiveLength::new(radius).unwrap()),
            range: None,
        });
    model.constraints.push(related(
        "on",
        coincident(SketchLocus::Center(eid("circle")), "line"),
    ));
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
    let center = format!("{}:center", entity("circle"));
    let point = out
        .entities
        .iter()
        .find(|candidate| candidate.id.as_str() == center)
        .expect("a point at the center");
    assert_eq!(
        point.roles,
        vec![EntityRole {
            of: cadmpeg_ir::design::ids::SketchEntityId::mint(entity("circle")).unwrap(),
            role: DefiningRole::Center,
        }]
    );
    let on = out
        .constraints
        .iter()
        .find(|candidate| candidate.id.as_str() == constraint("on"))
        .unwrap();
    assert!(
        matches!(&on.relation, SketchRelation::Coincident {
            a: Operand::Entity(a), ..
        } if a.as_str() == center),
        "{:#?}",
        on.relation
    );
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::DesignSketchLocusUnplaced.kind()));
}
