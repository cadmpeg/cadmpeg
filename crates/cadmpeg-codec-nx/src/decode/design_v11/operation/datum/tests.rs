// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::construction::{
    AnyConstruction, FrameValue, InputReference, PlaneValue, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::selection::{DatumPart, PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, Length, UnitVector3};
use cadmpeg_test_support::losses::charged_kind;

use crate::decode::design_v11::tests::{
    design_findings, history, install_expressions, operation, project_history,
};
use crate::loss::NxLossCode;
use crate::native::operation::{
    ConstructedDatum, DatumKind, Definition, NamedDatumTarget, Operation, PickedEdge, PickedFace,
};
use crate::om::datum_definitions::{
    DatumCoordinate, DatumGap, DatumInput, DatumOffset, DatumSense, DatumTarget,
};

fn at(x: f64, y: f64, z: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(x, y, z)).expect("a point")
}

fn origin() -> FinitePoint3 {
    at(0.0, 0.0, 0.0)
}

fn frame(key: &str, inputs: Vec<DatumInput<NamedDatumTarget>>) -> Operation {
    frame_at(origin(), key, inputs)
}

fn frame_at(
    origin: FinitePoint3,
    key: &str,
    inputs: Vec<DatumInput<NamedDatumTarget>>,
) -> Operation {
    let value = FrameValue {
        origin,
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    let kind = DatumKind::CoordinateSystem(Some(value));
    let datum = Box::new(ConstructedDatum { kind, inputs });
    operation(key, "DATUM_CSYS", Definition::ConstructedDatum(datum))
}

fn plane(key: &str, inputs: Vec<DatumInput<NamedDatumTarget>>) -> Operation {
    let value = PlaneValue {
        origin: origin(),
        normal: UnitVector3::Z_AXIS,
        x_axis: UnitVector3::X_AXIS,
    };
    let kind = DatumKind::Plane(Some(value));
    let datum = Box::new(ConstructedDatum { kind, inputs });
    operation(key, "DATUM_PLANE", Definition::ConstructedDatum(datum))
}

fn input(
    subject: Subject,
    relation: Relation,
    target: NamedDatumTarget,
) -> DatumInput<NamedDatumTarget> {
    DatumInput {
        subject,
        relation,
        target: Ok(target),
        sense: DatumSense::Same,
        offset: None,
    }
}

fn base(part: PrincipalEntity) -> NamedDatumTarget {
    DatumTarget::Datum {
        operation: frame("base", Vec::new()).id,
        part: Some(part),
    }
}

/// An operation that reads completely.
fn body() -> Operation {
    let parameters = std::collections::BTreeMap::new();
    operation("body", "BODY", Definition::Native { parameters })
}

fn edge() -> PickedEdge {
    let face = |label| PickedFace {
        feature: body().id,
        label,
        curve: None,
    };
    PickedEdge {
        faces: [face(7), face(8)],
        number: 1,
    }
}

/// Projects `datum` behind a fixed coordinate system and a body. The part has
/// the lengths `p1` and `p2`.
fn projected(datum: Operation) -> (CadIr, Vec<LossNote>) {
    let mut ir = CadIr::empty();
    install_expressions(&mut ir, &[("1", "p1", "2", None), ("2", "p2", "3", None)]);
    let operations = vec![frame("base", Vec::new()), body(), datum];
    let losses = project_history(&mut ir, &history(operations));
    assert_eq!(design_findings(&ir), Vec::<String>::new());
    (ir, losses)
}

fn incomplete(losses: &[LossNote]) -> usize {
    charged_kind(losses, &NxLossCode::FeatureConstructionIncomplete.kind()).len()
}

/// The inputs of the last datum.
macro_rules! inputs {
    ($ir:expr, $element:ident) => {{
        let feature = $ir.design.features.last().expect("a datum");
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            panic!("a datum");
        };
        let DatumElement::$element(construction) = &datum.element else {
            panic!("another element");
        };
        construction.inputs.clone()
    }};
}

fn picked(reference: Option<&InputReference>) -> PickTarget {
    let Some(InputReference::Picks(selection)) = reference else {
        panic!("a selection: {reference:?}");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("a named pick");
    };
    picks.as_slice()[0].target.clone()
}

#[test]
fn a_system_states_the_parts_of_another_one_and_is_complete() {
    let (ir, losses) = projected(frame(
        "system",
        vec![
            input(
                Subject::Whole,
                Relation::Coincident,
                base(PrincipalEntity::YzPlane),
            ),
            DatumInput {
                sense: DatumSense::Reversed(true),
                ..input(
                    Subject::XAxis,
                    Relation::Parallel,
                    base(PrincipalEntity::YAxis),
                )
            },
            input(
                Subject::Origin,
                Relation::Projection,
                base(PrincipalEntity::Origin),
            ),
        ],
    ));
    let inputs = inputs!(ir, Frame);
    let parts = [
        PrincipalEntity::YzPlane,
        PrincipalEntity::YAxis,
        PrincipalEntity::Origin,
    ];
    for (input, part) in inputs.iter().zip(parts) {
        let target = PickTarget::Datum {
            feature: frame("base", Vec::new()).id,
            part: Some(DatumPart::Principal(part)),
        };
        assert_eq!(picked(input.reference.as_ref()), target);
    }
    let reversed = inputs.iter().map(|input| input.reversed);
    let senses = [None, Some(true), None];
    assert_eq!(reversed.collect::<Vec<_>>(), senses);
    assert_eq!(incomplete(&losses), 0);
}

#[test]
fn a_point_on_an_edge_states_its_position_and_is_incomplete() {
    let position = at(1.0, 2.0, 3.0);
    let on_edge = DatumTarget::PointOnEdge {
        edge: edge(),
        position,
    };
    let (ir, losses) = projected(frame(
        "system",
        vec![input(Subject::Origin, Relation::Projection, on_edge)],
    ));
    let inputs = inputs!(ir, Frame);
    let Some(InputReference::Built(built)) = &inputs[0].reference else {
        panic!("a built point");
    };
    let AnyConstruction::Point(point) = built.as_ref() else {
        panic!("a point");
    };
    assert_eq!(point.resolved, Some(position));
    let [on_edge] = point.inputs.as_slice() else {
        panic!("one input");
    };
    assert!(matches!(
        picked(on_edge.reference.as_ref()),
        PickTarget::Entity(_)
    ));
    assert_eq!(incomplete(&losses), 1);
}

#[test]
fn an_edge_without_a_sense_and_an_unread_input_are_incomplete() {
    let along_edge = DatumInput {
        sense: DatumSense::Unread,
        ..input(
            Subject::XAxis,
            Relation::Parallel,
            DatumTarget::Edge(edge()),
        )
    };
    let (ir, losses) = projected(frame("system", vec![along_edge]));
    assert_eq!(inputs!(ir, Frame)[0].reversed, None);
    assert_eq!(incomplete(&losses), 1);

    let unread = DatumInput {
        target: Err(DatumGap::Name),
        ..input(
            Subject::Whole,
            Relation::Coincident,
            base(PrincipalEntity::XyPlane),
        )
    };
    let (ir, losses) = projected(frame("system", vec![unread]));
    let Some(InputReference::Picks(selection)) = &inputs!(ir, Frame)[0].reference else {
        panic!("a selection");
    };
    assert_eq!(selection.picks, Picks::Unread);
    assert_eq!(incomplete(&losses), 1);
}

#[test]
fn coordinates_bind_their_expressions() {
    let coordinate = |expression: Option<&str>| DatumCoordinate {
        value: 2.0,
        expression: expression.map(str::to_owned),
    };
    let system = |name| {
        let coordinates = DatumTarget::PointAt {
            coordinates: [
                coordinate(None),
                coordinate(Some(name)),
                coordinate(Some("p1")),
            ],
            position: at(2.0, 2.0, 2.0),
        };
        let point = input(Subject::Origin, Relation::Coincident, coordinates);
        projected(frame_at(at(2.0, 2.0, 2.0), "system", vec![point]))
    };
    let position = |ir: &CadIr| {
        let Some(InputReference::Built(built)) = &inputs!(ir, Frame)[0].reference else {
            panic!("a built point");
        };
        let Some(ScalarDimension::Position { x, y, z }) = &built.view().inputs()[0].value else {
            panic!("a position");
        };
        [x.clone(), y.clone(), z.clone()]
    };
    let literal = || Dimension::Literal(Length::new(2.0).expect("a length"));
    let (ir, losses) = system("p1");
    let driven = || Dimension::Parameter(ir.design.parameters[0].id.clone());
    assert_eq!(position(&ir), [literal(), driven(), driven()]);
    assert_eq!(incomplete(&losses), 0);

    // No length has this name, so the stored coordinate stays.
    let (unnamed, losses) = system("p7");
    assert_eq!(position(&unnamed), [literal(), literal(), driven()]);
    assert_eq!(incomplete(&losses), 1);
}

#[test]
fn a_plane_at_a_distance_binds_its_expression_with_its_sign() {
    let at = |expression: &str, against| DatumInput {
        offset: Some(DatumOffset {
            expression: expression.to_owned(),
            against,
        }),
        ..input(
            Subject::Whole,
            Relation::Offset,
            base(PrincipalEntity::XyPlane),
        )
    };
    let (ir, losses) = projected(plane("plane", vec![at("p2", false)]));
    let distance = ir.design.parameters[1].id.clone();
    let value = ScalarDimension::Length(Dimension::Parameter(distance.clone()));
    assert_eq!(inputs!(ir, Plane)[0].value, Some(value.clone()));
    assert_eq!(incomplete(&losses), 0);

    // A distance from a plane that is not read.
    let unread = DatumInput {
        target: Err(DatumGap::Name),
        ..at("p2", false)
    };
    let (ir, losses) = projected(plane("plane", vec![unread]));
    let input = &inputs!(ir, Plane)[0];
    assert_eq!(input.value, Some(value));
    assert!(input.role.is_some());
    assert_eq!(incomplete(&losses), 1);

    let (ir, losses) = projected(plane("plane", vec![at("p2", true)]));
    let value = ScalarDimension::Length(Dimension::Negated(distance));
    assert_eq!(inputs!(ir, Plane)[0].value, Some(value));
    assert_eq!(incomplete(&losses), 0);

    let (ir, losses) = projected(plane("plane", vec![at("p7", false)]));
    assert_eq!(inputs!(ir, Plane)[0].value, None);
    assert_eq!(incomplete(&losses), 1);
}
