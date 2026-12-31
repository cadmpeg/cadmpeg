//! The points and loci that the sketch entities and relations of a design name.

use super::super::{project, Incidence, Sketches};
use super::*;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::stated_relation::{FixedCoordinate, SameCoordinate};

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
                relation: SameCoordinate::try_new(at("stray"), at("p1"), FixedCoordinate::V)
                    .unwrap(),
            },
        ),
        related(
            "vertical_pair",
            SketchConstraintDefinition::SameCoordinate {
                relation: SameCoordinate::try_new(at("p0"), at("stray"), FixedCoordinate::U)
                    .unwrap(),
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
fn ellipse_loci_name_the_center_and_only_bounded_ends() {
    use cadmpeg_ir::scalar::FinitePoint2;
    use cadmpeg_ir::scalar::PositiveLength;

    for (range, locus, role, expected) in [
        (
            None,
            SketchLocus::Center(eid("ellipse")),
            "center",
            Some([15.0, 10.0]),
        ),
        (
            Some([0.0, std::f64::consts::FRAC_PI_2]),
            SketchLocus::Center(eid("ellipse")),
            "center",
            Some([15.0, 10.0]),
        ),
        (
            Some([0.0, std::f64::consts::FRAC_PI_2]),
            SketchLocus::Start(eid("ellipse")),
            "start",
            Some([15.0, 18.0]),
        ),
        (
            Some([0.0, std::f64::consts::FRAC_PI_2]),
            SketchLocus::End(eid("ellipse")),
            "end",
            Some([12.0, 10.0]),
        ),
        (None, SketchLocus::Start(eid("ellipse")), "start", None),
        (None, SketchLocus::End(eid("ellipse")), "end", None),
    ] {
        let mut model = model();
        model.constraints = vec![related("on", coincident(locus, "circle"))];
        model.entities.push(drawn(
            "ellipse",
            Some(SketchGeometry::Curve(PlanarCurve::Ellipse {
                center: FinitePoint2::new(Point2::new(15.0, 10.0)).unwrap(),
                major: UnitVector2::try_from([0.0, 1.0]).unwrap(),
                radii: [
                    PositiveLength::new(8.0).unwrap(),
                    PositiveLength::new(3.0).unwrap(),
                ],
                range: range.map(|angles| angles.map(|angle| Angle::new(angle).unwrap())),
            })),
        ));
        let (out, losses) = restated(&model, &NO_INCIDENCE);
        let id = format!("{}:{role}", entity("ellipse"));
        let point = out
            .entities
            .iter()
            .find(|candidate| candidate.id.as_str() == id);
        if let Some([u, v]) = expected {
            let point = point.expect("a point at the ellipse locus");
            let EntityDefinition::Free(PlanarCurve::Point(position)) = &point.definition else {
                panic!("a free point")
            };
            assert!((position.u - u).abs() < 1.0e-9);
            assert!((position.v - v).abs() < 1.0e-9);
            let [relation] = out.constraints.as_slice() else {
                panic!("one coincidence")
            };
            assert_eq!(relation.id.as_str(), constraint("on"));
            assert!(
                matches!(&relation.relation, SketchRelation::Coincident { a: Operand::Entity(a), .. } if a == &point.id)
            );
        } else {
            assert!(point.is_none());
        }
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::DesignSketchLocusUnplaced.kind())
                .count(),
            usize::from(expected.is_none())
        );
    }
}
