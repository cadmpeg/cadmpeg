// SPDX-License-Identifier: Apache-2.0
//! Every design type, written, read back strictly, and written again; the two
//! texts are equal.

use std::num::NonZeroI8;

use cadmpeg_core::text::NonBlankString;

use super::fixtures::{
    self, angle, container, feature, id, length, positive_length, real, selections, text,
};
use crate::design::construction::{kinds, FrameAxis, InputRole, Relation, Subject};
use crate::design::dimension::{Dimension, ParamRef, ParameterRef, RefTarget};
use crate::design::expr::{
    AddOp, BendVariable, BinaryOp, Constant, ExpressionToken, Function, Measure, MeasureKind,
    MeasureTarget, MulOp, Neutral, Node, UnaryOp,
};
use crate::design::names::{InstanceIndex, NativeName, NativeNameValue};
use crate::design::options::{
    BlankText, BodyForm, Boolean, BooleanOp, CornerRound, Hand, LimitOffset, LoopNesting,
    NativeOption, ProjectionDirection, SectionCondition, SheetOutput, SolidOutput, Solidify,
    Support, SymmetricMeasure, Targets, Thickness, ThinEnds, ThinWall, WallSide,
};
use crate::design::selection::{
    DatumPart, Fragment, OccurrencePath, Ordered, PathStep, StepRef, Unordered,
};
use crate::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, UnitSystem, ValueKind};
use crate::scalar::{Angle, FiniteReal, Length};
use crate::test_support::round_trip::Report;

fn native_options() -> Vec<NativeOption> {
    vec![
        NativeOption::Bool(Dimension::Literal(true)),
        NativeOption::Integer(Dimension::Literal(-3)),
        NativeOption::Real(Dimension::Literal(real(0.5))),
        NativeOption::Length(Dimension::Parameter(id("parameter", 1))),
        NativeOption::Angle(Dimension::Negated(id("parameter", 2))),
        NativeOption::Text(Dimension::Literal(text("blind"))),
        NativeOption::Blank(BlankText::new(" ".to_owned()).unwrap()),
        NativeOption::Selection(selections().remove(0)),
        NativeOption::OrderedSelection(selections().remove(1)),
        NativeOption::Point(fixtures::point(1.0, 2.0, 3.0)),
        NativeOption::Vector(
            crate::units::FiniteVector3::new(crate::math::Vector3::new(1.0, 2.0, 3.0)).unwrap(),
        ),
        NativeOption::Frame(fixtures::frame_value()),
        NativeOption::List(vec![NativeOption::List(vec![
            NativeOption::Length(Dimension::Parameter(id("parameter", 1))),
            NativeOption::Selection(selections().remove(0)),
        ])]),
    ]
}

fn thin_walls() -> Vec<ThinWall> {
    vec![
        ThinWall {
            ends: Some(ThinEnds::Capped(Dimension::Literal(positive_length(0.5)))),
            corner_round: Some(CornerRound::Round(Dimension::Literal(positive_length(0.2)))),
            ..ThinWall::new(Thickness::OneSide {
                value: Some(Dimension::Literal(positive_length(1.0))),
                side: Some(WallSide::Inside),
            })
        },
        ThinWall::new(Thickness::Symmetric(Dimension::Literal(positive_length(
            2.0,
        )))),
        ThinWall {
            start: Some(Thickness::OneSide {
                value: Some(Dimension::Literal(positive_length(2.0))),
                side: Some(WallSide::Outside),
            }),
            ..ThinWall::new(Thickness::Symmetric(Dimension::Literal(positive_length(
                1.0,
            ))))
        },
    ]
}

fn booleans() -> Vec<Boolean> {
    vec![
        Boolean::NewBody,
        Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::Selected(selections().remove(0))),
        },
        Boolean::Apply {
            op: BooleanOp::Join,
            targets: None,
        },
    ]
}

fn section_conditions() -> Vec<SectionCondition> {
    vec![
        SectionCondition::Free {
            support: Some(Support::Computed),
        },
        SectionCondition::Default,
        SectionCondition::Direction {
            direction: fixtures::direction_constructions().remove(0),
            angle: Some(Dimension::Literal(angle(0.1))),
            weight: None,
        },
        SectionCondition::NormalToProfile {
            angle: None,
            weight: None,
        },
        SectionCondition::Tangent {
            support: Some(Support::Faces(selections().remove(0))),
            weight: None,
            flip: Some(Dimension::Literal(false)),
        },
        SectionCondition::Curvature {
            support: None,
            weight: None,
            flip: None,
        },
        SectionCondition::Native(text("catia:mean")),
    ]
}

fn units() -> Vec<Unit> {
    let factor = |symbol, power| UnitFactor {
        symbol,
        power: NonZeroI8::new(power).unwrap(),
    };
    vec![
        Unit::default(),
        fixtures::mm(),
        Unit(vec![factor(UnitSymbol::In, 1), factor(UnitSymbol::Min, -1)]),
    ]
}

fn measures() -> Vec<Measure> {
    let kinds = [
        MeasureKind::Length,
        MeasureKind::Area,
        MeasureKind::Volume,
        MeasureKind::Mass,
        MeasureKind::Distance,
        MeasureKind::Angle,
        MeasureKind::Radius,
        MeasureKind::Coordinate(FrameAxis::Z),
    ];
    let mut out = kinds
        .into_iter()
        .map(|kind| Measure {
            kind,
            of: MeasureTarget::Model,
            cached: None,
        })
        .collect::<Vec<_>>();
    out.push(fixtures::measure());
    out
}

fn process_nodes() -> Vec<Node<ParamRef>> {
    vec![
        Node::Reference(ParamRef::Process(id("process-parameter", 1))),
        Node::Unary {
            op: UnaryOp::Negate,
            operand: Box::new(Node::Reference(ParamRef::Design(fixtures::parameter_ref(
                1,
            )))),
        },
    ]
}

#[test]
fn every_design_type_round_trips() {
    let mut report = Report::default();
    report.check_bytes("ConfigurationRef", fixtures::configuration_refs());
    report.check_bytes("Member", fixtures::members());
    report.check_bytes("Position", fixtures::positions());
    report.check_bytes("Evaluated", fixtures::evaluated());
    report.check_bytes("EntityRef", fixtures::entity_refs());
    report.check_bytes("RecordRef", fixtures::record_refs());
    report.check_bytes("NameTable", fixtures::name_tables());
    report.check_bytes("NameEntry", fixtures::name_entries());
    report.check_bytes("NativeName", vec![fixtures::native_name()]);
    report.check_bytes("NativeNameValue", fixtures::native_name_values());
    report.check_bytes("TopoName", fixtures::topo_names());
    report.check_bytes("NameKind", fixtures::name_kinds());
    report.check_bytes("Generator", fixtures::generators());
    report.check_bytes("GenerationRole", fixtures::generation_roles());
    report.check_bytes("HoleFaceRole", fixtures::hole_face_roles());
    report.check_bytes("SplitSide", fixtures::split_sides());
    report.check_bytes("Selection<Ordered>", fixtures::selections::<Ordered>());
    report.check_bytes("Selection<Unordered>", fixtures::selections::<Unordered>());
    report.check_bytes("Anchor", fixtures::anchors());
    report.check_bytes("Picks<Ordered>", fixtures::picks::<Ordered>());
    report.check_bytes("Picks<Unordered>", fixtures::picks::<Unordered>());
    report.check_bytes("Picked", fixtures::picks_full());
    report.check_bytes("PickTarget", fixtures::pick_targets());
    report.check_bytes("NativeOwner", fixtures::native_owners());
    report.check_bytes("PickContext", fixtures::pick_contexts());
    report.check_bytes("DefinitionRef", vec![fixtures::definition_ref()]);
    report.check_bytes("OccurrencePath", vec![fixtures::occurrence_path()]);
    report.check_bytes(
        "PathStep",
        vec![PathStep {
            occurrence: StepRef::Occurrence(id("occurrence", 2)),
            configuration: None,
        }],
    );
    report.check_bytes(
        "StepRef",
        vec![
            StepRef::Occurrence(id("occurrence", 1)),
            StepRef::Native(fixtures::native_name()),
        ],
    );
    report.check_bytes("PrincipalEntity", fixtures::principal_entities());
    report.check_bytes(
        "DatumPart",
        vec![
            DatumPart::Principal(fixtures::principal_entities()[0]),
            DatumPart::Point(2),
        ],
    );
    report.check_bytes("Witness", fixtures::witnesses());
    report.check_bytes("PickDomain", fixtures::pick_domains());
    report.check_bytes("RuleTerm<Ordered>", fixtures::rule_terms::<Ordered>());
    report.check_bytes("RuleTerm<Unordered>", fixtures::rule_terms::<Unordered>());
    report.check_bytes("SelectionRule", fixtures::selection_rules());
    report.check_bytes("Propagation", fixtures::propagations());
    report.check_bytes("Continuity", fixtures::continuities());
    report.check_bytes(
        "Construction<kinds::Point>",
        fixtures::point_constructions(),
    );
    report.check_bytes(
        "Construction<kinds::Direction>",
        fixtures::direction_constructions(),
    );
    report.check_bytes(
        "Construction<kinds::Axis>",
        fixtures::constructions::<kinds::Axis>(fixtures::axis_value(), fixtures::axis_value()),
    );
    report.check_bytes(
        "Construction<kinds::Plane>",
        fixtures::plane_constructions(),
    );
    report.check_bytes(
        "Construction<kinds::Frame>",
        fixtures::constructions::<kinds::Frame>(fixtures::frame_value(), fixtures::frame_value()),
    );
    let mut curves = fixtures::curve_values();
    let circle = curves.remove(2);
    let segment = curves.remove(0);
    report.check_bytes(
        "Construction<kinds::Curve>",
        fixtures::constructions::<kinds::Curve>(segment, circle),
    );
    report.check_bytes("ConstructionInput", fixtures::construction_inputs());
    report.check_bytes("InputReference", fixtures::input_references());
    report.check_bytes("AnyConstruction", fixtures::any_constructions());
    report.check_bytes(
        "InputRole",
        vec![InputRole {
            subject: Subject::ZAxis,
            relation: Relation::Parallel,
        }],
    );
    report.check_bytes("Subject", fixtures::subjects());
    report.check_bytes("Relation", fixtures::relations());
    report.check_bytes("ScalarDimension", fixtures::scalar_dimensions());
    report.check_bytes("PostStep", fixtures::post_steps());
    report.check_bytes("FrameAxis", vec![FrameAxis::X, FrameAxis::Y, FrameAxis::Z]);
    report.check_bytes("SourceMode", vec![fixtures::source_mode()]);
    report.check_bytes("AxisValue", vec![fixtures::axis_value()]);
    report.check_bytes("PlaneValue", vec![fixtures::plane_value()]);
    report.check_bytes("FrameValue", vec![fixtures::frame_value()]);
    report.check_bytes("CurveValue", fixtures::curve_values());
    report.check_bytes(
        "ValueKind",
        vec![
            ValueKind::Quantity(Quantity::LENGTH),
            ValueKind::Integer,
            ValueKind::Boolean,
            ValueKind::Text,
            ValueKind::Native(text("creo:yes_no")),
        ],
    );
    report.check_bytes("Quantity", vec![Quantity::AREA, Quantity::ANGLE]);
    report.check_bytes("Expression<ParameterRef>", fixtures::expressions());
    report.check_bytes("Expression<ParamRef>", fixtures::process_expressions());
    report.check_bytes(
        "Neutral<ParameterRef>",
        fixtures::nodes().into_iter().map(Neutral).collect(),
    );
    report.check_bytes(
        "Neutral<ParamRef>",
        process_nodes().into_iter().map(Neutral).collect(),
    );
    report.check_bytes(
        "ExpressionToken<ParameterRef>",
        vec![
            ExpressionToken::Text("+ 1".to_owned()),
            ExpressionToken::Reference(fixtures::parameter_ref(1)),
        ],
    );
    report.check_bytes(
        "ExpressionToken<ParamRef>",
        vec![ExpressionToken::Reference(ParamRef::Process(id(
            "process-parameter",
            1,
        )))],
    );
    report.check_bytes("ExpressionDialect", fixtures::dialects());
    report.check_bytes("ParameterRef", fixtures::parameter_refs());
    report.check_bytes(
        "RefTarget",
        vec![
            RefTarget::Parameter(id("parameter", 1)),
            RefTarget::External {
                definition: id("product-definition", 1),
                name: text("Length"),
            },
        ],
    );
    report.check_bytes(
        "ParamRef",
        vec![
            ParamRef::Process(id("process-parameter", 1)),
            ParamRef::Design(fixtures::parameter_ref(2)),
        ],
    );
    report.check_bytes("Node<ParameterRef>", fixtures::nodes());
    report.check_bytes("Node<ParamRef>", process_nodes());
    report.check_bytes("Constant", vec![Constant::Pi, Constant::E]);
    report.check_bytes(
        "BendVariable",
        vec![
            BendVariable::Angle,
            BendVariable::InsideRadius,
            BendVariable::Thickness,
        ],
    );
    report.check_bytes("UnaryOp", vec![UnaryOp::Negate, UnaryOp::Not]);
    report.check_bytes(
        "BinaryOp",
        vec![
            BinaryOp::Power,
            BinaryOp::Equal,
            BinaryOp::NotEqual,
            BinaryOp::Less,
            BinaryOp::LessEqual,
            BinaryOp::Greater,
            BinaryOp::GreaterEqual,
        ],
    );
    report.check_bytes("AddOp", vec![AddOp::Add, AddOp::Subtract]);
    report.check_bytes("MulOp", vec![MulOp::Multiply, MulOp::Divide]);
    report.check_bytes("Function", Function::ALL.to_vec());
    report.check_bytes("Unit", units());
    report.check_bytes("UnitFactor", units().remove(2).0);
    report.check_bytes("UnitSymbol", UnitSymbol::ALL.to_vec());
    report.check_bytes("Measure", measures());
    report.check_bytes(
        "MeasureKind",
        measures().into_iter().map(|measure| measure.kind).collect(),
    );
    report.check_bytes(
        "MeasureTarget",
        vec![MeasureTarget::Model, fixtures::measure().of],
    );
    report.check_bytes(
        "Dimension<Length>",
        vec![
            Dimension::<Length>::Literal(length(2.5)),
            Dimension::Parameter(id("parameter", 1)),
            Dimension::Negated(id("parameter", 1)),
        ],
    );
    report.check_bytes("Dimension<bool>", vec![Dimension::<bool>::Literal(false)]);
    report.check_bytes(
        "Dimension<Angle, ParamRef>",
        vec![
            Dimension::<Angle, ParamRef>::Literal(angle(0.5)),
            Dimension::Parameter(ParamRef::Process(id("process-parameter", 1))),
        ],
    );
    report.check_bytes(
        "Dimension<Hand>",
        vec![Dimension::<Hand>::Literal(Hand::Left)],
    );
    report.check_bytes(
        "Dimension<NonBlankString>",
        vec![Dimension::<NonBlankString>::Literal(text("M6"))],
    );
    report.check_bytes("Dimension<u32>", vec![Dimension::<u32>::Literal(4)]);
    report.check_bytes(
        "Dimension<FiniteReal>",
        vec![Dimension::<FiniteReal>::Literal(real(-0.5))],
    );
    report.check_bytes(
        "UnitSystem",
        vec![
            UnitSystem {
                length: UnitSymbol::In,
                angle: Some(UnitSymbol::Deg),
                mass: Some(UnitSymbol::Lb),
                time: Some(UnitSymbol::S),
            },
            UnitSystem {
                length: UnitSymbol::Mm,
                angle: None,
                mass: None,
                time: None,
            },
        ],
    );
    report.check_bytes("NativeOption", native_options());
    report.check_bytes("Hand", vec![Hand::Right, Hand::Left]);
    report.check_bytes(
        "LoopNesting",
        vec![
            LoopNesting::Alternate,
            LoopNesting::OneLevel,
            LoopNesting::Independent,
            LoopNesting::EveryLevel,
        ],
    );
    report.check_bytes(
        "SolidOutput",
        vec![
            SolidOutput {
                body: Some(BodyForm::Thin(thin_walls().remove(0))),
                boolean: Some(Boolean::NewBody),
            },
            SolidOutput {
                body: None,
                boolean: None,
            },
        ],
    );
    let mut forms = vec![BodyForm::Solid, BodyForm::Sheet];
    forms.extend(thin_walls().into_iter().map(BodyForm::Thin));
    report.check_bytes("BodyForm", forms);
    report.check_bytes("ThinWall", thin_walls());
    report.check_bytes(
        "CornerRound",
        vec![
            CornerRound::Sharp,
            CornerRound::Round(Dimension::Literal(positive_length(0.1))),
        ],
    );
    report.check_bytes(
        "Thickness",
        vec![
            Thickness::OneSide {
                value: Some(Dimension::Literal(positive_length(1.0))),
                side: None,
            },
            Thickness::Symmetric(Dimension::Literal(positive_length(1.0))),
            Thickness::Offsets {
                outside: Some(Dimension::Literal(length(1.0))),
                inside: Some(Dimension::Literal(length(-0.5))),
            },
            Thickness::Native(text("creo:both")),
        ],
    );
    report.check_bytes(
        "WallSide",
        vec![
            WallSide::Inside,
            WallSide::Outside,
            WallSide::Left,
            WallSide::Right,
            WallSide::Native(text("nx:centered")),
        ],
    );
    report.check_bytes(
        "ThinEnds",
        vec![
            ThinEnds::Capped(Dimension::Literal(positive_length(1.0))),
            ThinEnds::Merged,
        ],
    );
    report.check_bytes("Boolean", booleans());
    report.check_bytes(
        "BooleanOp",
        vec![
            BooleanOp::Join,
            BooleanOp::Cut,
            BooleanOp::Intersect,
            BooleanOp::Assemble,
            BooleanOp::Sew,
            BooleanOp::Compound,
            BooleanOp::Native(text("catia:remove_lump")),
        ],
    );
    report.check_bytes(
        "Targets",
        vec![Targets::All, Targets::Selected(selections().remove(0))],
    );
    report.check_bytes(
        "SheetOutput",
        vec![
            SheetOutput {
                solid: Some(Solidify::IfClosed),
                boolean: booleans().pop(),
            },
            SheetOutput {
                solid: None,
                boolean: None,
            },
        ],
    );
    report.check_bytes(
        "Solidify",
        vec![
            Solidify::Sheet,
            Solidify::IfClosed,
            Solidify::CapPlanarOpenings,
        ],
    );
    report.check_bytes(
        "SymmetricMeasure",
        vec![SymmetricMeasure::PerSide, SymmetricMeasure::Total],
    );
    report.check_bytes(
        "LimitOffset",
        vec![
            LimitOffset::Distance(Dimension::Literal(length(1.0))),
            LimitOffset::Translated(Dimension::Literal(length(-1.0))),
            LimitOffset::Angle(Dimension::Literal(angle(0.2))),
        ],
    );
    report.check_bytes("SectionCondition", section_conditions());
    report.check_bytes(
        "Support",
        vec![Support::Faces(selections().remove(0)), Support::Computed],
    );
    report.check_bytes(
        "ProjectionDirection",
        vec![
            ProjectionDirection::SurfaceNormal,
            ProjectionDirection::SketchNormal,
            ProjectionDirection::Along(fixtures::direction_constructions().remove(1)),
            ProjectionDirection::Native(text("nx:vector")),
        ],
    );
    report.check_bytes("SketchRegion", vec![fixtures::sketch_region()]);
    report.check_bytes("BoundaryUse", fixtures::sketch_region().outer);
    report.check_bytes("Fragment", vec![Fragment::of(2, 5)]);
    report.check_bytes("InstanceIndex", vec![InstanceIndex(vec![0, 3, -1])]);
    report.check_bytes("StateRef", fixtures::state_refs());
    report.check_bytes(
        "OccurrencePath through",
        vec![ParameterRef {
            target: RefTarget::Parameter(id("parameter", 1)),
            through: Some(OccurrencePath(Vec::new())),
        }],
    );
    report.check_bytes(
        "NativeName integers",
        vec![NativeName {
            codec: crate::codec_id!("creo"),
            value: NativeNameValue::Integers(Vec::new()),
        }],
    );
    report.check_bytes("ContainerId", vec![container(1)]);
    report.check_bytes("FeatureId", vec![feature(1)]);
    report.finish();
}
