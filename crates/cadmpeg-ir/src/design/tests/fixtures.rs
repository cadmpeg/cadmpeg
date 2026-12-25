// SPDX-License-Identifier: Apache-2.0
//! Hand-built values of the design types, one or more per variant.

use std::collections::BTreeMap;
use std::fmt::Debug;

use cadmpeg_core::text::NonBlankString;

use crate::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, ConstructionKind, FrameAxis, FrameValue,
    InputReference, InputRole, PostStep, Relation, ScalarDimension, SourceMode, Subject,
};
use crate::design::dimension::{Dimension, ParameterRef, RefTarget};
use crate::design::expr::{
    BendVariable, BinaryOp, Constant, Expression, ExpressionDialect, ExpressionToken, Function,
    Measure, MeasureKind, MeasureTarget, Neutral, Node, UnaryOp,
};
use crate::design::ids::{ContainerId, FeatureId, ParameterId};
use crate::design::names::{NameEntry, NameKind, NameTable, NativeName, NativeNameValue, TopoName};
use crate::design::options::{NativeOption, NativeOptions};
use crate::design::refs::{ConfigurationRef, EntityRef, RecordRef};
use crate::design::selection::NativeSelections;
use crate::design::selection::{
    Anchor, DatumPart, MemberOrder, Members, OccurrencePath, PathStep, PickContext, PickDomain,
    PickTarget, Picked, Picks, PrincipalEntity, Selection, StepRef, Witness,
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
use crate::math::Point3;
use crate::scalar::{FiniteReal, Length, NonNegativeReal};
use crate::units::FinitePoint3;
use crate::units::UnitVector3;

pub(super) fn id<T>(kind: &str, key: u32) -> T
where
    T: TryFrom<String>,
    T::Error: Debug,
{
    T::try_from(format!("test:design:{kind}#{key}")).unwrap()
}

pub(super) fn text(value: &str) -> NonBlankString {
    NonBlankString::new(value).unwrap()
}

pub(super) fn length(value: f64) -> Length {
    Length::new(value).unwrap()
}

pub(super) fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).unwrap()
}

pub(super) fn point(x: f64, y: f64, z: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3 { x, y, z }).unwrap()
}

pub(super) fn feature(key: u32) -> FeatureId {
    id("feature", key)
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

pub(super) fn generated(key: u32) -> TopoName {
    TopoName::Generated {
        kind: NameKind::Face,
        feature: feature(key),
        role: None,
        generator: None,
        index: None,
    }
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

pub(super) fn picked(key: u32) -> Picked {
    Picked {
        target: PickTarget::Entity(generated(key)),
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

pub(super) fn frame_value() -> FrameValue {
    FrameValue {
        origin: point(1.0, 2.0, 3.0),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    }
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

pub(super) fn members_of<O: MemberOrder>(keys: &[u32]) -> Members<Picked, O> {
    Members::new(keys.iter().map(|key| picked(*key)).collect()).unwrap()
}

pub(super) fn selections<O: MemberOrder>() -> Vec<Selection<O>> {
    vec![
        Selection {
            at: Anchor::Input,
            picks: Picks::Named(members_of(&[1])),
            native: None,
        },
        Selection {
            at: Anchor::Current,
            picks: Picks::Unread,
            native: Some(NativeSelections::try_from(vec!["Edge<1>".to_owned()]).unwrap()),
        },
    ]
}

pub(super) fn source_mode() -> SourceMode {
    let options = NativeOptions::from([
        (
            crate::codec_name!("sldprt:flip"),
            NativeOption::Bool(Dimension::Literal(true)),
        ),
        (
            crate::codec_name!("sldprt:offset"),
            NativeOption::Length(Dimension::Literal(length(2.5))),
        ),
    ]);
    SourceMode {
        codec: crate::codec_id!("sldprt"),
        method: NativeNameValue::Integers(vec![4]),
        native_options: options,
        source_settings: NativeOptions::new(),
    }
}

pub(super) fn construction_inputs() -> Vec<ConstructionInput> {
    vec![
        ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Offset,
            }),
            reference: Some(InputReference::Picks(selections().remove(0))),
            value: Some(ScalarDimension::Length(Dimension::Literal(length(5.0)))),
            reversed: Some(false),
        },
        ConstructionInput {
            role: None,
            reference: None,
            value: None,
            reversed: None,
        },
    ]
}

pub(super) fn constructions<K: ConstructionKind>(
    resolved: K::Value,
    configuration: K::Value,
) -> Vec<Construction<K>> {
    vec![
        Construction {
            inputs: construction_inputs(),
            after: vec![PostStep::Flip(Dimension::Literal(true))],
            solution: Some(0),
            mode: Some(source_mode()),
            resolved: Some(resolved),
            resolved_in: BTreeMap::from([(id("configuration", 1), configuration)]),
        },
        Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: None,
            resolved_in: BTreeMap::new(),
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
