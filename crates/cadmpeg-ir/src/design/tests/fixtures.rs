// SPDX-License-Identifier: Apache-2.0
//! Hand-built values of the design types, one or more per variant.

use crate::test_support::design_root::{
    constructions, feature, frame_value, generated, id, picked, point, selections,
};
use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;

use crate::design::construction::{kinds, AxisValue, Construction, FrameAxis};
use crate::design::dimension::{ParameterRef, RefTarget};
use crate::design::expr::{
    BendVariable, BinaryOp, Constant, Expression, ExpressionDialect, ExpressionToken, Function,
    Measure, MeasureKind, MeasureTarget, Neutral, Node, UnaryOp,
};
use crate::design::ids::{ContainerId, ParameterId};
use crate::design::names::{NameEntry, NameTable, NativeName, NativeNameValue};
use crate::design::refs::{ConfigurationRef, EntityRef, RecordRef};
use crate::design::selection::{
    DatumPart, OccurrencePath, PathStep, PickContext, PickDomain, PickTarget, Picked,
    PrincipalEntity, StepRef, Witness,
};
use crate::design::units::{Unit, UnitSymbol};
use crate::document::Topology;
use crate::examples::unit_cube;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::ProceduralCurve;
use crate::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, OccurrenceId, PcurveId, PointId,
    ProceduralCurveId, ProceduralSurfaceId, RegionId, ShellId, SubdId, SurfaceId, VertexId,
};
use crate::scalar::{FiniteReal, NonNegativeReal};
use crate::units::UnitVector3;

pub(super) fn text(value: &str) -> NonBlankString {
    NonBlankString::new(value).unwrap()
}

pub(super) fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).unwrap()
}

pub(super) fn container(key: u32) -> ContainerId {
    id("container", key)
}

pub(super) fn parameter_ref(key: u32) -> ParameterRef {
    ParameterRef {
        target: RefTarget::Parameter(id::<ParameterId>("parameter", key)),
        through: None,
    }
}

pub(super) fn native_name() -> NativeName {
    NativeName {
        codec: crate::codec_id!("sldprt"),
        value: NativeNameValue::Text(text("Face1")),
    }
}

pub(super) fn entity_refs() -> Vec<EntityRef> {
    vec![
        EntityRef::Body(id::<BodyId>("body", 1)),
        EntityRef::Face(id::<FaceId>("face", 1)),
        EntityRef::Edge(id::<EdgeId>("edge", 1)),
        EntityRef::Vertex(id::<VertexId>("vertex", 1)),
        EntityRef::Surface(id::<SurfaceId>("surface", 1)),
        EntityRef::Curve(id::<CurveId>("curve", 1)),
        EntityRef::Subd(id::<SubdId>("subd", 1)),
    ]
}

pub(super) fn record_refs() -> Vec<RecordRef> {
    vec![
        RecordRef::Body(id::<BodyId>("body", 1)),
        RecordRef::Region(id::<RegionId>("region", 1)),
        RecordRef::Shell(id::<ShellId>("shell", 1)),
        RecordRef::Face(id::<FaceId>("face", 1)),
        RecordRef::Loop(id::<LoopId>("loop", 1)),
        RecordRef::Coedge(id::<CoedgeId>("coedge", 1)),
        RecordRef::Edge(id::<EdgeId>("edge", 1)),
        RecordRef::Vertex(id::<VertexId>("vertex", 1)),
        RecordRef::Point(id::<PointId>("point", 1)),
        RecordRef::Surface(id::<SurfaceId>("surface", 1)),
        RecordRef::Curve(id::<CurveId>("curve", 1)),
        RecordRef::Subd(id::<SubdId>("subd", 1)),
        RecordRef::Pcurve(id::<PcurveId>("pcurve", 1)),
        RecordRef::ProceduralSurface(id::<ProceduralSurfaceId>("procedural-surface", 1)),
        RecordRef::ProceduralCurve(id::<ProceduralCurveId>("procedural-curve", 1)),
    ]
}

pub(super) fn name_entries() -> Vec<NameEntry> {
    vec![
        NameEntry {
            name: Some(generated(1)),
            native: Some(native_name()),
        },
        NameEntry {
            name: None,
            native: None,
        },
    ]
}

pub(super) fn name_tables() -> Vec<NameTable> {
    let entries = entity_refs()
        .into_iter()
        .zip(name_entries().into_iter().cycle())
        .collect::<BTreeMap<_, _>>();
    vec![NameTable::default(), NameTable::from(entries)]
}

pub(super) fn witness_body() -> Topology {
    let mut body = unit_cube().unwrap().geometry;
    let owner = body.curves[0].id.clone();
    body.add_procedural_curve(
        &owner,
        ProceduralCurve::new(
            ProceduralCurveId::mint("test:design:construction#witness").unwrap(),
            ProceduralCurveDefinition::Exact { cache: None },
        ),
    )
    .unwrap();
    body
}

pub(super) fn witnesses() -> Vec<Witness> {
    vec![
        Witness {
            point: Some(point(0.5, 0.0, -1.25)),
            direction: Some(UnitVector3::Z_AXIS),
            endpoints: Some([point(0.0, 0.0, 0.0), point(10.0, 0.0, 0.0)]),
            frame: Some(frame_value()),
            curves: Vec::new(),
            surface: None,
            body: Some(Box::new(witness_body())),
        },
        Witness {
            point: None,
            direction: None,
            endpoints: None,
            frame: None,
            curves: Vec::new(),
            surface: None,
            body: None,
        },
    ]
}

pub(super) fn occurrence_path() -> OccurrencePath {
    OccurrencePath(vec![
        PathStep {
            occurrence: StepRef::Occurrence(id::<OccurrenceId>("occurrence", 1)),
            configuration: Some(ConfigurationRef::Named(text("Large"))),
        },
        PathStep {
            occurrence: StepRef::Native(native_name()),
            configuration: None,
        },
    ])
}

pub(super) fn picks_full() -> Vec<Picked> {
    vec![
        picked(1),
        Picked {
            target: PickTarget::Datum {
                feature: feature(2),
                part: Some(DatumPart::Principal(PrincipalEntity::XyPlane)),
            },
            context: Some(PickContext::Occurrence(occurrence_path())),
            native: Some(native_name()),
            domain: Some(PickDomain::EdgeInterval {
                start: real(0.0),
                end: real(1.0),
            }),
            witness: witnesses().into_iter().next(),
            resolved: Some(vec![EntityRef::Face(id("face", 2))]),
            resolution: None,
        },
    ]
}

pub(super) fn axis_value() -> AxisValue {
    AxisValue {
        origin: point(0.0, 0.0, 0.0),
        direction: UnitVector3::Z_AXIS,
    }
}

pub(super) fn direction_constructions() -> Vec<Construction<kinds::Direction>> {
    constructions(UnitVector3::X_AXIS, UnitVector3::Y_AXIS)
}

pub(super) fn mm() -> Unit {
    Unit::from(UnitSymbol::Mm)
}

pub(super) fn number(value: f64, unit: Unit) -> Node<ParameterRef> {
    Node::Number {
        value: NonNegativeReal::new(value).unwrap(),
        unit,
    }
}

pub(super) fn measure() -> Measure {
    Measure {
        kind: MeasureKind::Coordinate(FrameAxis::Y),
        of: MeasureTarget::Selection(selections().remove(0)),
        cached: Some(real(12.5)),
    }
}

pub(super) fn nodes() -> Vec<Node<ParameterRef>> {
    let leaf = || Box::new(Node::Reference(parameter_ref(1)));
    vec![
        number(10.0, mm()),
        Node::Constant(Constant::Pi),
        Node::Constant(Constant::E),
        Node::Boolean(true),
        Node::Text("say \"hi\" \\ there".to_owned()),
        Node::Reference(parameter_ref(1)),
        Node::Measure(Box::new(measure())),
        Node::LawParameter,
        Node::Bend(BendVariable::InsideRadius),
        Node::Unary {
            op: UnaryOp::Negate,
            operand: leaf(),
        },
        Node::Unary {
            op: UnaryOp::Not,
            operand: Box::new(Node::Boolean(false)),
        },
        Node::Binary {
            op: BinaryOp::Power,
            left: leaf(),
            right: Box::new(number(2.0, Unit::default())),
        },
        Node::Call {
            function: Function::Atan2,
            args: vec![*leaf(), Node::Reference(parameter_ref(2))],
        },
        Node::branch(
            Node::Boolean(true),
            number(1.0, Unit::default()),
            number(0.0, Unit::default()),
        ),
    ]
}

pub(super) fn expressions() -> Vec<Expression<ParameterRef>> {
    let mut out = nodes()
        .into_iter()
        .map(|node| Expression::Neutral(Neutral(node)))
        .collect::<Vec<_>>();
    out.push(Expression::Source {
        dialect: ExpressionDialect::SolidWorks,
        tokens: vec![
            ExpressionToken::Reference(parameter_ref(1)),
            ExpressionToken::Text(" * 2".to_owned()),
        ],
        unplaced: vec![parameter_ref(2)],
    });
    out
}
