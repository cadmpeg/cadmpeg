// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::ids::{SketchConstraintId, SketchId};
use crate::design::ops::sketch::Planar;

fn entity(key: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("test:design:entity#{key}")).expect("entity")
}

struct SketchEntry {
    id: SketchEntityId,
    class: Option<EntityClass>,
    bounded: Option<bool>,
    positions: Vec<[f64; 2]>,
}

#[derive(Default)]
struct Sketch(Vec<SketchEntry>);

impl Sketch {
    fn with(mut self, key: &str, class: Option<EntityClass>, positions: &[[f64; 2]]) -> Self {
        self.0.push(SketchEntry {
            id: entity(key),
            class,
            bounded: None,
            positions: positions.to_vec(),
        });
        self
    }

    fn with_bounded(mut self, key: &str, class: Option<EntityClass>, bounded: bool) -> Self {
        self.0.push(SketchEntry {
            id: entity(key),
            class,
            bounded: Some(bounded),
            positions: Vec::new(),
        });
        self
    }
}

impl SketchPlaces<Planar> for Sketch {
    fn entity(&self, entity: &SketchEntityId) -> Operand<Planar> {
        Operand::Entity(entity.clone())
    }

    fn point(&mut self, curve: &SketchEntityId, point: CurvePoint) -> Option<Operand<Planar>> {
        self.position((curve, Some(point)))?;
        let tail = IdentityKeyTail::percent_encode(&format!("/{}", point.name()));
        let id = Identity::from(curve.clone()).with_key_tail(&tail);
        Some(Operand::Entity(SketchEntityId::from(id)))
    }

    fn position(&mut self, (entity, point): Place<'_, SketchEntityId>) -> Option<[f64; 2]> {
        let entry = self.0.iter().find(|entry| &entry.id == entity)?;
        let index = match point {
            None | Some(CurvePoint::Start) => 0,
            Some(CurvePoint::Center) => 1,
            Some(CurvePoint::End) => 2,
        };
        entry.positions.get(index).copied()
    }

    fn class(&self, entity: &SketchEntityId) -> Option<EntityClass> {
        self.0.iter().find(|entry| &entry.id == entity)?.class
    }

    fn bounded(&self, entity: &SketchEntityId) -> Option<bool> {
        self.0.iter().find(|entry| &entry.id == entity)?.bounded
    }
}

fn length_value(value: f64) -> ScalarDimension {
    ScalarDimension::Length(Dimension::Literal(Length::new(value).expect("length")))
}

fn relations(statement: Option<Statement<Planar>>) -> Vec<(String, SketchRelation<Planar>)> {
    let Some(Statement::Relations(first, further)) = statement else {
        panic!("typed relations, not {statement:?}");
    };
    std::iter::once((String::new(), first))
        .chain(further)
        .collect()
}

fn on(a: &str, b: &str) -> SketchRelation<Planar> {
    SketchRelation::Coincident {
        a: Operand::Entity(entity(a)),
        b: Operand::Entity(entity(b)),
    }
}

fn distance(
    a: Operand<Planar>,
    b: Operand<Planar>,
    along: DistanceAxis<Planar>,
    value: f64,
) -> SketchRelation<Planar> {
    SketchRelation::Distance {
        a,
        b,
        along: Some(along),
        doubled: None,
        sides: None,
        value: Dimension::Literal(Length::new(value).expect("length")),
    }
}

#[test]
fn a_group_of_points_forms_a_chain() {
    let mut sketch = Sketch::default();
    for key in ["a", "b", "c"] {
        sketch = sketch.with(key, Some(EntityClass::Point), &[[0.0, 0.0]]);
    }
    let [a, b, c] = ["a", "b", "c"].map(entity);
    let stated = StatedRelation::Coincident(vec![(&a, None), (&b, None), (&a, None), (&c, None)]);
    assert_eq!(
        relations(stated.typed(&mut sketch, None, false)),
        [
            (String::new(), on("a", "b")),
            ("/coincident/1".to_owned(), on("b", "c")),
        ]
    );
}

#[test]
fn a_point_of_a_group_lies_on_each_curve() {
    let mut sketch = Sketch::default()
        .with("line", Some(EntityClass::Line), &[])
        .with("point", Some(EntityClass::Point), &[[0.0, 0.0]])
        .with("circle", Some(EntityClass::Circle), &[]);
    let [line, point, circle] = ["line", "point", "circle"].map(entity);
    let stated = StatedRelation::Coincident(vec![(&line, None), (&point, None), (&circle, None)]);
    assert_eq!(
        relations(stated.typed(&mut sketch, None, false)),
        [
            (String::new(), on("point", "line")),
            ("/coincident/1".to_owned(), on("point", "circle")),
        ]
    );
}

#[test]
fn a_group_without_a_known_point_has_no_typed_relation() {
    let mut sketch = Sketch::default()
        .with("line", Some(EntityClass::Line), &[])
        .with("unread", None, &[])
        .with("point", Some(EntityClass::Point), &[[0.0, 0.0]])
        .with("circle", Some(EntityClass::Circle), &[]);
    let [line, unread, point, circle] = ["line", "unread", "point", "circle"].map(entity);
    let mut typed = |members: [&SketchEntityId; 3]| {
        let stated = StatedRelation::<Planar>::Coincident(members.map(|id| (id, None)).to_vec());
        stated.typed(&mut sketch, None, false)
    };
    assert_eq!(typed([&line, &unread, &point]), None);
    assert_eq!(typed([&line, &circle, &unread]), None);
    let repeated = typed([&point, &point, &point]);
    assert_eq!(repeated, Some(Statement::OnePoint));
}

#[test]
fn one_radius_of_several_circles_is_a_dimension_and_an_equality() {
    let mut sketch = Sketch::default()
        .with("a", Some(EntityClass::Circle), &[])
        .with("b", Some(EntityClass::Circle), &[])
        .with("line", Some(EntityClass::Line), &[]);
    let [a, b, line] = ["a", "b", "line"].map(entity);
    let stated = StatedRelation::Radial {
        of: vec![&a, &b],
        measure: RadialMeasure::Diameter,
    };
    let found = relations(stated.typed(&mut sketch, Some(&length_value(4.0)), false));
    let [(_, dimension), (tail, equal)] = found.as_slice() else {
        panic!("two relations, not {found:?}");
    };
    assert!(matches!(
        dimension,
        SketchRelation::Radial { of, measure: RadialMeasure::Diameter, .. } if *of == a
    ));
    assert_eq!(tail, "/equal");
    assert_eq!(
        *equal,
        SketchRelation::Equal {
            members: vec![Operand::Entity(a.clone()), Operand::Entity(b.clone())],
        }
    );
    let mixed = StatedRelation::Radial {
        of: vec![&a, &line],
        measure: RadialMeasure::Diameter,
    };
    assert_eq!(
        mixed.typed(&mut sketch, Some(&length_value(4.0)), false),
        None
    );
    assert_eq!(stated.typed(&mut sketch, None, false), None);
}

#[test]
fn a_driven_radius_is_typed_on_one_circle_only() {
    let mut sketch = Sketch::default()
        .with("a", Some(EntityClass::Circle), &[])
        .with("b", Some(EntityClass::Circle), &[]);
    let [a, b] = ["a", "b"].map(entity);
    let value = length_value(4.0);
    let mut typed = |of| {
        let stated = StatedRelation::Radial {
            of,
            measure: RadialMeasure::Radius,
        };
        stated.typed(&mut sketch, Some(&value), true)
    };
    assert_eq!(relations(typed(vec![&a])).len(), 1);
    assert_eq!(typed(vec![&a, &b]), None);
}

#[test]
fn coradial_circles_have_one_center_and_one_radius() {
    let mut sketch = Sketch::default()
        .with("a", Some(EntityClass::Circle), &[])
        .with("b", Some(EntityClass::Circle), &[])
        .with("line", Some(EntityClass::Line), &[]);
    let [a, b, line] = ["a", "b", "line"].map(entity);
    let stated = StatedRelation::<Planar>::Coradial([(&a, None), (&b, None)]);
    let (first, second) = (Operand::Entity(a.clone()), Operand::Entity(b.clone()));
    assert_eq!(
        relations(stated.typed(&mut sketch, None, false)),
        [
            (
                String::new(),
                SketchRelation::Concentric {
                    a: first.clone(),
                    b: second.clone(),
                }
            ),
            (
                "/equal".to_owned(),
                SketchRelation::Equal {
                    members: vec![first, second],
                }
            ),
        ]
    );
    let mixed = StatedRelation::<Planar>::Coradial([(&a, None), (&line, None)]);
    assert_eq!(mixed.typed(&mut sketch, None, false), None);
}

#[test]
fn a_distance_along_an_axis_goes_in_the_direction_of_the_axis() {
    let mut sketch = Sketch::default()
        .with("high", Some(EntityClass::Point), &[[0.0, 5.0]])
        .with("low", Some(EntityClass::Point), &[[2.0, 1.0]]);
    let [high, low] = ["high", "low"].map(entity);
    let mut first = |along| {
        let stated = StatedRelation::Distance {
            between: [(&high, None), (&low, None)],
            along,
            doubled: false,
            signed: false,
        };
        let found = relations(stated.typed(&mut sketch, Some(&length_value(4.0)), false));
        match &found[0].1 {
            SketchRelation::Distance {
                a: Operand::Entity(a),
                ..
            } => a.clone(),
            other => panic!("a distance, not {other:?}"),
        }
    };
    assert_eq!(first(DistanceAxis::Vertical), low);
    assert_eq!(first(DistanceAxis::Horizontal), high);
    assert_eq!(first(DistanceAxis::Aligned), high);
}

#[test]
fn a_signed_distance_keeps_the_order_of_its_places() {
    let mut sketch = Sketch::default()
        .with("high", Some(EntityClass::Point), &[[0.0, 5.0]])
        .with("low", Some(EntityClass::Point), &[[2.0, 1.0]]);
    let [high, low] = ["high", "low"].map(entity);
    let stated = StatedRelation::Distance {
        between: [(&high, None), (&low, None)],
        along: DistanceAxis::Vertical,
        doubled: false,
        signed: true,
    };
    assert_eq!(
        relations(stated.typed(&mut sketch, Some(&length_value(-4.0)), false)),
        [(
            String::new(),
            distance(
                Operand::Entity(high.clone()),
                Operand::Entity(low.clone()),
                DistanceAxis::Vertical,
                -4.0
            )
        )]
    );
}

#[test]
fn the_length_of_a_line_is_the_distance_of_its_ends() {
    let mut sketch = Sketch::default()
        .with(
            "line",
            Some(EntityClass::Line),
            &[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]],
        )
        .with("unbounded", Some(EntityClass::Line), &[])
        .with(
            "arc",
            Some(EntityClass::Circle),
            &[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]],
        );
    let mut length_of = |key| {
        let of = entity(key);
        let stated = StatedRelation::Length(&of);
        relations(stated.typed(&mut sketch, Some(&length_value(2.0)), false)).remove(0)
    };
    let end = |name| Operand::Entity(entity(&format!("line/{name}")));
    assert_eq!(
        length_of("line").1,
        distance(end("start"), end("end"), DistanceAxis::Aligned, 2.0)
    );
    for key in ["unbounded", "arc"] {
        assert!(matches!(
            length_of(key).1,
            SketchRelation::Length { of, .. } if of == [entity(key)]
        ));
    }
}

#[test]
fn the_origin_and_an_axis_are_two_members_of_a_group() {
    struct Frame;
    impl SketchPlaces<Planar> for Frame {
        fn entity(&self, id: &SketchEntityId) -> Operand<Planar> {
            Operand::Frame(if *id == entity("origin") {
                PrincipalEntity::Origin
            } else {
                PrincipalEntity::XAxis
            })
        }
        fn point(&mut self, _: &SketchEntityId, _: CurvePoint) -> Option<Operand<Planar>> {
            None
        }
        fn position(&mut self, _: Place<'_, SketchEntityId>) -> Option<[f64; 2]> {
            None
        }
        fn class(&self, _: &SketchEntityId) -> Option<EntityClass> {
            None
        }
        fn bounded(&self, _: &SketchEntityId) -> Option<bool> {
            None
        }
    }
    let [origin, axis] = ["origin", "axis"].map(entity);
    let typed = |members: [&SketchEntityId; 2]| {
        let stated = StatedRelation::<Planar>::Coincident(members.map(|id| (id, None)).to_vec());
        stated.typed(&mut Frame, None, false)
    };
    assert_eq!(
        relations(typed([&origin, &axis])),
        [(
            String::new(),
            SketchRelation::Coincident {
                a: Operand::Frame(PrincipalEntity::Origin),
                b: Operand::Frame(PrincipalEntity::XAxis),
            }
        )]
    );
    assert_eq!(typed([&axis, &axis]), Some(Statement::OnePoint));
}

#[test]
fn a_relation_on_an_operand_of_another_class_has_no_typed_form() {
    let mut sketch = Sketch::default()
        .with("line", Some(EntityClass::Line), &[[0.0, 0.0]])
        .with(
            "circle",
            Some(EntityClass::Circle),
            &[[0.0, 0.0], [1.0, 1.0]],
        );
    let [line, circle] = ["line", "circle"].map(entity);
    let concentric = StatedRelation::Concentric([(&circle, None), (&line, None)]);
    assert_eq!(concentric.typed(&mut sketch, None, false), None);
    let horizontal = StatedRelation::Horizontal((&circle, None), None);
    assert_eq!(horizontal.typed(&mut sketch, None, false), None);
    let tangent = StatedRelation::Tangent([(&line, Some(CurvePoint::Start)), (&circle, None)]);
    assert_eq!(tangent.typed(&mut sketch, None, false), None);
}

#[test]
fn a_native_relation_names_the_curve_of_a_point_that_it_does_not_have() {
    let mut sketch = Sketch::default()
        .with("line", Some(EntityClass::Line), &[[0.0, 0.0]])
        .with("point", Some(EntityClass::Point), &[[0.0, 0.0]]);
    let [line, point] = ["line", "point"].map(entity);
    let stated = StatedRelation::Coincident(vec![
        (&point, None),
        (&line, Some(CurvePoint::Center)),
        (&line, Some(CurvePoint::Start)),
    ]);
    let kind = cadmpeg_core::nonblank_literal!("test:on");
    let stored = vec![Operand::Entity(point.clone())];
    let SketchRelation::Native { operands, .. } =
        stated.native(kind, stored, &mut sketch, Vec::new())
    else {
        panic!("a native relation");
    };
    assert_eq!(
        operands,
        [point, line, entity("line/start")].map(Operand::Entity)
    );
}

#[test]
fn each_constraint_of_a_record_refers_to_the_record() {
    let relation = on("a", "b");
    let statement = Statement::Relations(
        relation.clone(),
        vec![("/equal".to_owned(), relation.clone())],
    );
    let record = Identity::new("test:native:relation#7").expect("record");
    let name = CodecName::new(&cadmpeg_core::codec_id!("test"), "flags").expect("name");
    let options = NativeOptions::from([(name, NativeOption::unsigned(3))]);
    let constraints = statement.constraints(
        SketchConstraintId::mint("test:design:constraint#7").expect("constraint"),
        &SketchId::mint("test:design:sketch#1").expect("sketch"),
        options.clone(),
        Some(&record),
    );
    let found = constraints
        .iter()
        .map(|held| (held.id.as_str(), &held.native_options, &held.native_ref))
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            ("test:design:constraint#7", &options, &Some(record.clone())),
            (
                "test:design:constraint#7/equal",
                &NativeOptions::new(),
                &Some(record)
            ),
        ]
    );
}

#[test]
fn an_unresolved_operand_carries_the_most_exact_name_that_its_record_has() {
    let kind = cadmpeg_core::nonblank_literal!("Line");
    let native = |index, record| {
        let operand = StoredOperand {
            index,
            record,
            ..StoredOperand::new(&kind)
        };
        let operand = operand.unresolved::<Planar>(cadmpeg_core::codec_id!("test"), &Anchor::Input);
        let Operand::Model(selection) = operand else {
            panic!("a selection");
        };
        let Picks::Named(members) = selection.picks else {
            panic!("a named pick");
        };
        members.as_slice()[0]
            .native
            .clone()
            .expect("native name")
            .value
    };
    let text = |text: &str| NativeNameValue::Text(NonBlankString::new(text).expect("text"));
    assert_eq!(native(Some(4), Some("record 9")), text("record 9"));
    assert_eq!(
        native(Some(4), Some(" ")),
        NativeNameValue::Integers(vec![4])
    );
    assert_eq!(native(None, None), text("Line"));
}

#[test]
fn angle_between_rejects_non_line_operands() {
    let mut sketch = Sketch::default()
        .with("circle", Some(EntityClass::Circle), &[])
        .with("line", Some(EntityClass::Line), &[]);
    let [circle, line] = ["circle", "line"].map(entity);
    let stated = StatedRelation::<Planar>::Angle([(&circle, None), (&line, None)]);
    let value = ScalarDimension::Angle(Dimension::Literal(
        crate::scalar::Angle::new(std::f64::consts::FRAC_PI_4).expect("angle"),
    ));
    assert_eq!(stated.typed(&mut sketch, Some(&value), false), None);
}

#[test]
fn sweep_rejects_non_arc_entity() {
    let mut sketch = Sketch::default()
        .with("line", Some(EntityClass::Line), &[])
        .with_bounded("circle", Some(EntityClass::Circle), false)
        .with_bounded("arc", Some(EntityClass::Circle), true)
        .with_bounded("ellipse", Some(EntityClass::Ellipse), false)
        .with_bounded("elliptic_arc", Some(EntityClass::Ellipse), true);
    let value = ScalarDimension::Angle(Dimension::Literal(
        crate::scalar::Angle::new(std::f64::consts::FRAC_PI_4).expect("angle"),
    ));
    for rejected in ["line", "circle", "ellipse"] {
        let id = entity(rejected);
        let stated = StatedRelation::<Planar>::Sweep(&id);
        assert_eq!(
            stated.typed(&mut sketch, Some(&value), false),
            None,
            "{rejected}"
        );
    }
    for accepted in ["arc", "elliptic_arc"] {
        let id = entity(accepted);
        let stated = StatedRelation::<Planar>::Sweep(&id);
        assert!(
            stated.typed(&mut sketch, Some(&value), false).is_some(),
            "{accepted}"
        );
    }
}

#[test]
fn midpoint_rejects_unbounded_curve() {
    let mut sketch = Sketch::default()
        .with("point", Some(EntityClass::Point), &[[0.0, 0.0]])
        .with_bounded("circle", Some(EntityClass::Circle), false)
        .with_bounded("infinite", Some(EntityClass::Line), false)
        .with_bounded("arc", Some(EntityClass::Circle), true)
        .with("unknown", Some(EntityClass::Line), &[]);
    let point = entity("point");
    for rejected in ["circle", "infinite"] {
        let curve = entity(rejected);
        let stated = StatedRelation::<Planar>::Midpoint {
            point: (&point, None),
            of: &curve,
        };
        assert_eq!(stated.typed(&mut sketch, None, false), None, "{rejected}");
    }
    for accepted in ["arc", "unknown"] {
        let curve = entity(accepted);
        let stated = StatedRelation::<Planar>::Midpoint {
            point: (&point, None),
            of: &curve,
        };
        assert!(
            stated.typed(&mut sketch, None, false).is_some(),
            "{accepted}"
        );
    }
}

#[test]
fn sweep_accepts_concentric_with_unknown_boundedness() {
    let mut sketch = Sketch::default()
        .with("ellipse", Some(EntityClass::Ellipse), &[])
        .with("circle", Some(EntityClass::Circle), &[])
        .with("line", Some(EntityClass::Line), &[]);
    let value = ScalarDimension::Angle(Dimension::Literal(
        crate::scalar::Angle::new(std::f64::consts::FRAC_PI_4).expect("angle"),
    ));
    for accepted in ["ellipse", "circle"] {
        let id = entity(accepted);
        let stated = StatedRelation::<Planar>::Sweep(&id);
        assert!(
            stated.typed(&mut sketch, Some(&value), false).is_some(),
            "{accepted}"
        );
    }
    let line = entity("line");
    assert_eq!(
        StatedRelation::<Planar>::Sweep(&line).typed(&mut sketch, Some(&value), false),
        None
    );
}

#[test]
fn planar_curve_is_bounded_matches_spatial_carrier_forms() {
    use crate::design::ops::sketch::{BoundedCurve, PlanarCurve, SpatialCurve};
    use crate::geometry::sampled::{PolylineCurve, PolylineSamples, PolylineVertex};
    use crate::geometry::InlineCurve;
    use crate::math::Point3;
    let polyline = PolylineCurve::new(
        PolylineSamples::Parameterized {
            vertices: vec![
                PolylineVertex {
                    parameter: 0.0,
                    point: Point3::new(0.0, 0.0, 0.0),
                },
                PolylineVertex {
                    parameter: 1.0,
                    point: Point3::new(1.0, 0.0, 0.0),
                },
            ]
            .try_into()
            .expect("nonempty polyline"),
        },
        0.01,
    )
    .expect("polyline");
    let curve = PlanarCurve::Spatial(SpatialCurve::Bounded(BoundedCurve::new(
        InlineCurve::Polyline(polyline),
    )));
    assert!(curve.is_bounded());
}

#[test]
fn a_dimension_takes_its_parameter_and_else_the_stored_literal() {
    let parameter = ParameterId::mint("test:design:parameter#d1").expect("parameter");
    let stored = FiniteReal::new(2.0).expect("finite");
    let dimension =
        |parameter, stored| ScalarDimension::or_stored(parameter, Quantity::LENGTH, stored);
    assert_eq!(
        dimension(Some(&parameter), Some(stored)),
        ScalarDimension::bound(parameter.clone(), Quantity::LENGTH)
    );
    assert_eq!(
        dimension(None, Some(stored)),
        ScalarDimension::literal(stored, Quantity::LENGTH)
    );
    assert_eq!(dimension(None, None), None);
}
