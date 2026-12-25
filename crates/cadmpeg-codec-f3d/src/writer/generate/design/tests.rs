// SPDX-License-Identifier: Apache-2.0
//! The geometry-true form of a design scope: what a written file decodes
//! back to, and the losses the writer charges.

use cadmpeg_test_support::design::bare_feature;
use cadmpeg_test_support::design::length_parameter;
use cadmpeg_test_support::losses::charged;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::num::NonZeroI8;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder, MissingStateForm};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::container::{Container, Folder, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::expr::{
    AddOp, Expression, ExpressionDialect, ExpressionToken, MulOp, Neutral, Node,
};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{ArrangementId, ContainerId, EvaluationId};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue, Tolerance,
};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::pmi::{FitZone, LimitsAndFits};
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::NonNegativeReal;
use cadmpeg_ir::transform::Transform;

use crate::loss::F3dLossCode;
use crate::test_support::native_fixture::{f3d_native, f3d_native_mut};
use crate::F3dCodec;

const SKETCH: &str = "test:design:feature#sketch";
const EXTRUDE: &str = "test:design:feature#extrude";
const HOLE: &str = "test:design:feature#hole";

fn parameter_id(name: &str) -> ParameterId {
    ParameterId::mint(format!("test:design:parameter#{name}")).expect("identity grammar")
}

fn reference(name: &str) -> Node<ParameterRef> {
    Node::Reference(ParameterRef {
        target: RefTarget::Parameter(parameter_id(name)),
        through: None,
    })
}

fn number(value: f64, unit: Option<UnitSymbol>) -> Node<ParameterRef> {
    Node::Number {
        value: NonNegativeReal::new(value).expect("a nonnegative test value"),
        unit: Unit(
            unit.into_iter()
                .map(|symbol| UnitFactor {
                    symbol,
                    power: NonZeroI8::new(1).expect("power 1"),
                })
                .collect(),
        ),
    }
}

fn neutral(node: Node<ParameterRef>) -> ParameterDefinition {
    ParameterDefinition::Expression(Expression::Neutral(Neutral(node)))
}

fn parameter(
    key: &str,
    name: &str,
    definition: ParameterDefinition,
    value: Option<f64>,
) -> DesignParameter {
    length_parameter(parameter_id(key), root(), name, definition, value)
}

fn root() -> ProductDefinitionId {
    ProductDefinitionId::mint("test:design:product#root").expect("identity grammar")
}

fn feature(id: &str, family: OperationFamily) -> Feature {
    bare_feature(
        FeatureId::mint(id).expect("identity grammar"),
        FeatureOperation::unresolved(family),
    )
}

/// The unit cube with a timeline of an unresolved sketch and extrude, and
/// four parameters: `Width = 60 mm`, `Half = Width / 2`, `Wall` in another
/// dialect, and the extrude's `D1 = 2 mm`.
fn scoped_cube() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let timeline = ContainerId::mint("test:design:container#timeline").expect("identity grammar");
    let sketch = FeatureId::mint(SKETCH).expect("identity grammar");
    let extrude = FeatureId::mint(EXTRUDE).expect("identity grammar");
    ir.design.features.extend([
        feature(SKETCH, OperationFamily::Sketch),
        feature(EXTRUDE, OperationFamily::Extrude),
    ]);
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: timeline.clone(),
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(sketch), Member::Feature(extrude.clone())],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    ir.design.scopes.push(DesignScope {
        definition: root(),
        roots: vec![timeline],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![CurrentState {
            at: Position::After(Member::Feature(extrude.clone())),
            bodies: vec![ir.geometry.bodies[0].id.clone()],
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: None,
        }],
        unproduced: BTreeSet::default(),
        unstated: None,
    });
    let mut owned = parameter(
        "d1",
        "D1",
        neutral(number(2.0, Some(UnitSymbol::Mm))),
        Some(2.0),
    );
    owned.owner = Some(ParameterOwner::Feature(extrude));
    ir.design.parameters.extend([
        parameter(
            "width",
            "Width",
            neutral(number(60.0, Some(UnitSymbol::Mm))),
            Some(60.0),
        ),
        parameter(
            "half",
            "Half",
            neutral(Node::mul(
                reference("width"),
                MulOp::Divide,
                number(2.0, None),
            )),
            Some(30.0),
        ),
        parameter(
            "wall",
            "Wall",
            ParameterDefinition::Expression(Expression::Source {
                dialect: ExpressionDialect::SolidWorks,
                tokens: vec![ExpressionToken::Text("5".into())],
                unplaced: Vec::new(),
            }),
            Some(5.0),
        ),
        owned,
    ]);
    ir
}

fn write(ir: &CadIr) -> (ExportReport, CadIr) {
    let (report, decoded, _) = write_bytes(ir);
    (report, decoded)
}

fn write_bytes(ir: &CadIr) -> (ExportReport, CadIr, Vec<u8>) {
    write_bytes_as(ir, MissingStateForm::GeometryTrue)
}

/// [`write_bytes`] in the form `missing_states`.
fn write_bytes_as(ir: &CadIr, missing_states: MissingStateForm) -> (ExportReport, CadIr, Vec<u8>) {
    let mut bytes = Vec::new();
    let report = F3dCodec
        .plan(EncodeInput::new(ir, None).with_missing_states(missing_states))
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("the writer writes the design scope");
    let decoded = crate::test_support::native_fixture::decode_full(&bytes);
    crate::test_support::assert_decodes_back(&report, decoded.report());
    (report, decoded.into_parts().0, bytes)
}

/// The item tail of a decoded scope: its family, state bytes, `s0`, `s1`,
/// and current and preceding history-state identities.
type Tail = (String, [u8; 3], bool, bool, Option<i64>, Option<i64>);

/// The item tails of the decoded scopes that store one, in record order.
fn tails(decoded: &CadIr) -> Vec<Tail> {
    let mut scopes = f3d_native(decoded).design_parameter_scopes;
    scopes.sort_by_key(|scope| scope.record_index);
    scopes
        .iter()
        .filter_map(|scope| {
            let flags = scope.tail_flags?;
            Some((
                format!("{:?}", scope.kind()),
                flags.stored_state(),
                flags.no_result,
                flags.rolled_back,
                scope.history_state_id(),
                scope.previous_history_state_id(),
            ))
        })
        .collect()
}

/// Makes the records of each of `ids` fail to write in every attempt on
/// this thread while the returned guard lives.
#[must_use]
fn fail_records<'a>(ids: impl IntoIterator<Item = &'a str>) -> FailingRecords {
    super::FAIL_RECORDS.with(|fail| {
        fail.borrow_mut().extend(ids.into_iter().map(str::to_owned));
    });
    FailingRecords
}

/// Clears the identities [`fail_records`] made fail when it drops.
struct FailingRecords;

impl Drop for FailingRecords {
    fn drop(&mut self) {
        super::FAIL_RECORDS.with(|fail| fail.borrow_mut().clear());
    }
}

fn loss<'a>(report: &'a ExportReport, code: &str) -> Vec<&'a str> {
    charged(&report.losses, code)
}

/// The one residual note of `report` that holds `fragment`.
#[track_caller]
fn residual_note<'a>(report: &'a ExportReport, fragment: &str, expected: &str) -> &'a str {
    let notes = loss(report, "export/record.residual-unavailable")
        .into_iter()
        .filter(|message| message.contains(fragment))
        .collect::<Vec<_>>();
    let [note] = notes.as_slice() else {
        panic!("{expected}: {:#?}", report.losses);
    };
    note
}

/// The decoded parameter named `name`: its expression and its length in
/// millimetres.
fn decoded(ir: &CadIr, name: &str) -> Option<(String, f64)> {
    let native = f3d_native(ir);
    let parameter = native
        .design_parameters
        .iter()
        .find(|parameter| parameter.name() == name)?;
    Some((
        parameter.expression().to_owned(),
        parameter.evaluated_value().get() * 10.0,
    ))
}

fn assert_length(ir: &CadIr, name: &str, expression: &str, millimetres: f64) {
    let (text, value) = decoded(ir, name).unwrap_or_else(|| {
        panic!(
            "{name} decodes as a length parameter: {:#?}",
            ir.design.parameters
        )
    });
    assert_eq!(text, expression, "{name}");
    assert!((value - millimetres).abs() < 1e-9, "{name}: {value}");
}

#[test]
fn fusion_arithmetic_keeps_its_source_spelling_and_recomputes_after_an_edit() {
    let mut ir = scoped_cube();
    ir.design.parameters = vec![
        parameter(
            "d1",
            "d1",
            neutral(number(10.0, Some(UnitSymbol::Mm))),
            Some(10.0),
        ),
        parameter(
            "d9",
            "d9",
            ParameterDefinition::Expression(Expression::Source {
                dialect: ExpressionDialect::Fusion,
                tokens: vec![
                    ExpressionToken::Reference(ParameterRef {
                        target: RefTarget::Parameter(parameter_id("d1")),
                        through: None,
                    }),
                    ExpressionToken::Text(" - 1 mm".into()),
                ],
                unplaced: Vec::new(),
            }),
            Some(9.0),
        ),
    ];
    let (_, _, bytes) = write_bytes(&ir);
    let source = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let mut target = CadIr::from_json(&source.ir().to_canonical_json().unwrap()).unwrap();
    let find = |name: &str| {
        target
            .design
            .parameters
            .iter()
            .position(|p| p.name.as_ref().is_some_and(|n| n.as_str() == name))
            .unwrap()
    };
    let (d1, d9) = (find("d1"), find("d9"));
    let id = target.design.parameters[d1].id.clone();
    let formula = cadmpeg_ir::design::expr::parse(
        "$0 - 1[mm]",
        &[ParameterRef {
            target: RefTarget::Parameter(id.clone()),
            through: None,
        }],
        &[],
    )
    .unwrap();
    assert_eq!(target.design.parameters[d9].definition, neutral(formula));
    assert_eq!(
        source
            .source_fidelity()
            .annotations
            .exactness()
            .get(target.design.parameters[d9].id.as_str())
            .and_then(|note| note.fields().get("definition.value")),
        Some(&cadmpeg_ir::Exactness::Derived)
    );
    target
        .edit(&Strictness::default())
        .unwrap()
        .set_parameter_expression(
            &id,
            Expression::Neutral(Neutral(number(17.0, Some(UnitSymbol::Mm)))),
        )
        .unwrap();
    assert_eq!(
        target.design.parameters[d9].value,
        Some(ParameterValue::Number(crate::test_support::real(16.0)))
    );
    for sidecar in [Some(source.source_fidelity()), None] {
        let mut bytes = Vec::new();
        F3dCodec
            .plan(EncodeInput::new(&target, sidecar))
            .unwrap()
            .write_to(&mut bytes)
            .unwrap();
        let back = F3dCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        assert_length(back.ir(), "d9", "d1 - 1 mm", 16.0);
    }
}

#[test]
fn user_parameters_are_written_and_decode_by_name_and_value() {
    let (_, ir) = write(&scoped_cube());
    assert_length(&ir, "Width", "60 mm", 60.0);
    assert_length(&ir, "Half", "(Width / 2)", 30.0);
    assert_length(&ir, "Wall", "5 mm", 5.0);
    assert!(ir
        .design
        .parameters
        .iter()
        .filter(|parameter| matches!(
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("Width" | "Half" | "Wall")
        ))
        .all(|parameter| parameter.owner.is_none()));
    assert_eq!(ir.geometry.bodies.len(), 1);
}

#[test]
fn a_parameter_of_another_dialect_is_written_as_its_value() {
    let (report, _) = write(&scoped_cube());
    let flattened = loss(&report, "export/parameter.flattened");
    assert_eq!(flattened.len(), 1, "{:#?}", report.losses);
    assert!(flattened[0].contains(parameter_id("wall").as_str()));
    assert!(!flattened[0].contains(parameter_id("width").as_str()));
}

#[test]
fn a_model_parameter_of_an_unwritten_feature_is_written_as_a_user_parameter() {
    let (report, ir) = write(&scoped_cube());
    assert_length(&ir, "D1", "2 mm", 2.0);
    let missing = loss(&report, "export/evaluation.missing");
    assert_eq!(missing.len(), 1, "{:#?}", report.losses);
    assert!(
        missing[0].contains(&format!("{EXTRUDE} (")),
        "{}",
        missing[0]
    );
    assert!(missing[0].contains(parameter_id("d1").as_str()));
}

#[test]
fn every_feature_not_written_is_charged_evaluation_missing() {
    let (report, _) = write(&scoped_cube());
    let missing = loss(&report, "export/evaluation.missing");
    assert_eq!(missing.len(), 1, "{:#?}", report.losses);
    assert!(missing[0].contains(SKETCH) && missing[0].contains(EXTRUDE));
    assert!(loss(
        &report,
        &F3dLossCode::WriterParameterOmitted.kind().to_string()
    )
    .is_empty());
}

/// A rigid group of the timeline is charged by name with the reason the
/// writer leaves it out.
#[test]
fn a_rigid_group_is_charged_evaluation_missing_as_no_joint_written() {
    const GROUP: &str = "test:design:feature#group";
    let mut ir = scoped_cube();
    let path = |name: &str| {
        OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(
                OccurrenceId::mint(format!("test:model:occurrence#{name}"))
                    .expect("identity grammar"),
            ),
            configuration: None,
        }])
    };
    let mut group = feature(GROUP, OperationFamily::Joint);
    group.definition.operation =
        FeatureOperation::RigidGroup(Box::new(cadmpeg_ir::design::ops::assembly::RigidGroup {
            members: [path("a"), path("b")].into(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }));
    ir.design.features.push(group);
    let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
        panic!("the timeline")
    };
    members.push(Member::Feature(
        FeatureId::mint(GROUP).expect("identity grammar"),
    ));
    let saved =
        CadIr::from_json(&ir.to_canonical_json().expect("CADIR JSON")).expect("read CADIR JSON");
    let (report, _, bytes) = write_bytes(&ir);
    let (saved_report, _, saved_bytes) = write_bytes(&saved);
    assert!(bytes == saved_bytes, "direct and CADIR JSON output differ");
    assert_eq!(report.losses, saved_report.losses);
    let missing = loss(&report, "export/evaluation.missing");
    assert!(
        missing.iter().any(|message| message.contains(GROUP)
            && message.contains("the writer writes no joint or rigid group")),
        "{:#?}",
        report.losses
    );
}

#[test]
fn an_illegal_name_is_renamed() {
    let mut ir = scoped_cube();
    ir.design.parameters.push(parameter(
        "thickness",
        "wall thickness",
        neutral(number(3.0, Some(UnitSymbol::Mm))),
        Some(3.0),
    ));
    let (report, decoded_ir) = write(&ir);
    assert_length(&decoded_ir, "wall_thickness", "3 mm", 3.0);
    let renamed = report
        .losses
        .iter()
        .find(|loss| loss.code.to_string() == "export/parameter.renamed")
        .expect("a renamed parameter is charged");
    assert_eq!(renamed.severity, Severity::Info);
    assert!(renamed.message.contains(parameter_id("thickness").as_str()));
    assert!(renamed
        .message
        .contains("`wall thickness` -> `wall_thickness`"));
}

/// A made name does not take the name that a later parameter states.
#[test]
fn a_renamed_parameter_leaves_a_later_legal_name_alone() {
    let mut ir = scoped_cube();
    for (position, name) in ["x y", "x_y", "x_y_2"].into_iter().enumerate() {
        let millimetres = f64::from(u8::try_from(position).expect("position")) + 3.0;
        let mut parameter = parameter(
            &format!("p{position}"),
            name,
            neutral(number(millimetres, Some(UnitSymbol::Mm))),
            Some(millimetres),
        );
        parameter.position = u32::try_from(position).ok();
        ir.design.parameters.push(parameter);
    }
    let (_, decoded_ir) = write(&ir);
    assert_length(&decoded_ir, "x_y", "3 mm", 3.0);
    assert_length(&decoded_ir, "x_y_3", "4 mm", 4.0);
    assert_length(&decoded_ir, "x_y_2", "5 mm", 5.0);
}

/// The parameters of one owner take their names in the order of their
/// stated positions.
#[test]
fn parameters_are_named_in_the_order_of_their_positions() {
    let mut ir = scoped_cube();
    for (key, position, millimetres) in [("a", 1, 3.0), ("b", 0, 4.0)] {
        let mut parameter = parameter(
            key,
            "x y",
            neutral(number(millimetres, Some(UnitSymbol::Mm))),
            Some(millimetres),
        );
        parameter.position = Some(position);
        ir.design.parameters.push(parameter);
    }
    let (_, decoded_ir) = write(&ir);
    assert_length(&decoded_ir, "x_y", "4 mm", 4.0);
    assert_length(&decoded_ir, "x_y_2", "3 mm", 3.0);
}

#[test]
fn a_parameter_with_no_cache_and_no_expressible_expression_is_not_written() {
    let mut ir = scoped_cube();
    ir.design.parameters.push(parameter(
        "uncached",
        "Uncached",
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::SolidWorks,
            tokens: vec![ExpressionToken::Text("\"D1@Sketch1\" * 2".into())],
            unplaced: Vec::new(),
        }),
        None,
    ));
    let (report, decoded_ir) = write(&ir);
    assert!(decoded(&decoded_ir, "Uncached").is_none());
    assert!(loss(&report, "export/parameter.flattened")
        .iter()
        .any(|message| message.contains("no cached value")
            && message.contains(parameter_id("uncached").as_str())));
}

#[test]
fn a_source_text_with_an_unplaced_reference_is_written_as_its_value() {
    let mut ir = scoped_cube();
    ir.design.parameters.push(parameter(
        "double",
        "Double",
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens: vec![ExpressionToken::Text("Breadth * 2".into())],
            unplaced: vec![ParameterRef {
                target: RefTarget::Parameter(parameter_id("width")),
                through: None,
            }],
        }),
        Some(120.0),
    ));
    let (report, decoded_ir) = write(&ir);
    assert_length(&decoded_ir, "Double", "120 mm", 120.0);
    assert!(loss(&report, "export/parameter.flattened")
        .iter()
        .any(|message| message.contains(parameter_id("double").as_str())));
}

#[test]
fn a_value_with_no_finite_literal_in_its_unit_is_written_in_its_canonical_unit() {
    let mut ir = scoped_cube();
    let mut spin = parameter("spin", "Spin", ParameterDefinition::Unset, Some(1.0e307));
    spin.kind = Some(ValueKind::Quantity(Quantity::ANGLE));
    let huge = parameter(
        "huge",
        "Huge",
        neutral(Node::mul(
            number(1.0e300, Some(UnitSymbol::Mm)),
            MulOp::Multiply,
            number(1.0e300, None),
        )),
        None,
    );
    let back = parameter(
        "back",
        "Back",
        neutral(Node::mul(
            number(1.0, Some(UnitSymbol::Mm)),
            MulOp::Divide,
            Node::mul(number(1.0, None), MulOp::Divide, number(0.0, None)),
        )),
        None,
    );
    let twice = parameter(
        "twice",
        "Twice",
        neutral(Node::mul(
            reference("huge"),
            MulOp::Multiply,
            number(2.0, None),
        )),
        Some(5.0),
    );
    ir.design.parameters.extend([spin, huge, back, twice]);
    let (report, decoded_ir) = write(&ir);
    let native = f3d_native(&decoded_ir);
    let spin = native
        .design_parameters
        .iter()
        .find(|parameter| parameter.name() == "Spin")
        .expect("Spin is written");
    assert!(spin.expression().ends_with(" rad"), "{}", spin.expression());
    assert!(native
        .design_parameters
        .iter()
        .all(|parameter| parameter.name() != "Huge" && parameter.name() != "Back"));
    assert_length(&decoded_ir, "Twice", "5 mm", 5.0);
    assert!(
        loss(&report, "export/parameter.flattened")
            .iter()
            .any(
                |message| message.contains("reference parameters the file does not write")
                    && message.contains(parameter_id("twice").as_str())
            ),
        "{:#?}",
        report.losses
    );
    let unwritable = loss(&report, "export/value.unwritable");
    assert!(
        unwritable
            .iter()
            .any(|message| message.contains("canonical unit")
                && message.contains(parameter_id("spin").as_str())),
        "{unwritable:#?}"
    );
    assert!(
        unwritable
            .iter()
            .any(|message| message.contains("no finite number")
                && message.contains(parameter_id("huge").as_str())
                && message.contains(parameter_id("back").as_str())),
        "{unwritable:#?}"
    );
}

#[test]
fn a_reference_cycle_is_written_as_a_cached_value_where_it_is_broken() {
    let mut ir = scoped_cube();
    ir.design.parameters.extend([
        parameter("a", "A", neutral(reference("b")), Some(7.0)),
        parameter("b", "B", neutral(reference("a")), Some(7.0)),
    ]);
    let (report, decoded_ir) = write(&ir);
    assert_length(&decoded_ir, "A", "7 mm", 7.0);
    assert_length(&decoded_ir, "B", "A", 7.0);
    let flattened = loss(&report, "export/parameter.flattened").join(" ");
    assert!(
        !flattened.contains(parameter_id("a").as_str())
            && !flattened.contains(parameter_id("b").as_str()),
        "{flattened}"
    );
    assert!(loss(&report, "export/dependency.cycle-broken")
        .iter()
        .any(|message| message.contains(parameter_id("a").as_str())
            && !message.contains(parameter_id("b").as_str())));
}

#[test]
fn a_reference_cycle_is_broken_at_a_parameter_with_a_cached_value() {
    let mut ir = scoped_cube();
    ir.design.parameters.extend([
        parameter("a", "A", neutral(reference("b")), None),
        parameter("b", "B", neutral(reference("a")), Some(7.0)),
    ]);
    let (report, decoded_ir) = write(&ir);
    assert_length(&decoded_ir, "A", "B", 7.0);
    assert_length(&decoded_ir, "B", "7 mm", 7.0);
    assert!(loss(&report, "export/dependency.cycle-broken")
        .iter()
        .any(|message| message.contains(parameter_id("b").as_str())
            && !message.contains(parameter_id("a").as_str())));
}

#[test]
fn a_parameter_that_depends_on_a_cycle_keeps_its_expression() {
    let mut ir = scoped_cube();
    ir.design.parameters.extend([
        parameter(
            "a_user",
            "User",
            neutral(Node::add(
                reference("b"),
                AddOp::Add,
                number(1.0, Some(UnitSymbol::Mm)),
            )),
            Some(8.0),
        ),
        parameter("b", "B", neutral(reference("c")), Some(7.0)),
        parameter("c", "C", neutral(reference("b")), Some(7.0)),
    ]);
    let (report, decoded_ir) = write(&ir);
    assert_length(&decoded_ir, "User", "(B + 1 mm)", 8.0);
    assert_length(&decoded_ir, "B", "7 mm", 7.0);
    assert_length(&decoded_ir, "C", "B", 7.0);
    let flattened = loss(&report, "export/parameter.flattened").join(" ");
    for name in ["a_user", "b", "c"] {
        assert!(
            !flattened.contains(parameter_id(name).as_str()),
            "{flattened}"
        );
    }
    let charged = loss(&report, "export/dependency.cycle-broken").join(" ");
    assert!(charged.contains(parameter_id("b").as_str()), "{charged}");
    assert!(
        !charged.contains(parameter_id("a_user").as_str()),
        "{charged}"
    );
    assert!(!charged.contains(parameter_id("c").as_str()), "{charged}");
}

#[test]
fn unwritten_parameter_tolerances_are_reported() {
    use cadmpeg_ir::design::parameter::{Deviations, LimitSide};
    use cadmpeg_ir::scalar::FiniteReal;
    let mut ir = scoped_cube();
    for (id, tolerance) in [
        (
            "deviations",
            Tolerance::Deviations(Deviations {
                lower: FiniteReal::new(-0.1).unwrap(),
                upper: FiniteReal::new(0.2).unwrap(),
            }),
        ),
        ("basic", Tolerance::Basic),
        ("limit", Tolerance::SingleLimit(LimitSide::Minimum)),
    ] {
        ir.design.parameters.push(DesignParameter {
            tolerance: Some(tolerance),
            ..parameter(id, id, neutral(number(8.0, None)), Some(8.0))
        });
    }
    ir.design.parameters.push(DesignParameter {
        tolerance: Some(Tolerance::Basic),
        ..parameter("unwritten", "Unwritten", ParameterDefinition::Driven, None)
    });
    let (report, _) = write(&ir);
    let tolerance = loss(
        &report,
        &F3dLossCode::WriterParameterToleranceOmitted
            .kind()
            .to_string(),
    )
    .join(" ");
    for id in ["deviations", "basic", "limit", "unwritten"] {
        assert!(tolerance.contains(parameter_id(id).as_str()));
    }
}

#[test]
fn a_fit_is_written_as_no_tolerance() {
    let mut ir = scoped_cube();
    ir.design.parameters.extend([DesignParameter {
        tolerance: Some(Tolerance::Fit {
            fit: LimitsAndFits {
                form_variance: cadmpeg_core::text::NonBlankString::new("H").unwrap(),
                zone: FitZone::Hole,
                grade: cadmpeg_core::text::NonBlankString::new("7").unwrap(),
                source: None,
            },
            mate: None,
            deviations: None,
        }),
        ..parameter("bore", "Bore", neutral(number(8.0, None)), Some(8.0))
    }]);
    let (report, _) = write(&ir);
    let dropped_fits = loss(&report, "export/fit.dropped");
    assert_eq!(dropped_fits.len(), 1);
    assert!(dropped_fits[0].contains(parameter_id("bore").as_str()));
    let severities = report
        .losses
        .iter()
        .filter(|loss| loss.code.local_code().ends_with(".dropped"))
        .map(|loss| loss.severity)
        .collect::<Vec<_>>();
    assert!(severities
        .iter()
        .all(|severity| *severity == Severity::Warning));
}

#[test]
fn a_comment_is_written_with_its_parameter() {
    let mut ir = scoped_cube();
    ir.design.parameters[0].comment = Some("overall width".into());
    let (_, decoded_ir) = write(&ir);
    assert_length(&decoded_ir, "Width", "60 mm", 60.0);
    assert!(f3d_native(&decoded_ir)
        .design_parameters
        .iter()
        .any(
            |parameter| parameter.name() == "Width" && parameter.comment() == Some("overall width")
        ));
}

#[test]
fn a_failure_of_the_design_module_drops_the_design_not_the_body() {
    super::FAIL_NEXT_PLAN.with(|fail| fail.set(1));
    let (report, ir) = write(&scoped_cube());
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert!(loss(&report, "export/evaluation.missing")
        .iter()
        .any(
            |message| message.contains("a test failure of the design module")
                && message.contains(SKETCH)
        ));
    assert!(report.losses.iter().any(|loss| {
        loss.code.to_string() == F3dLossCode::WriterParameterOmitted.kind().to_string()
            && loss.message.contains(parameter_id("width").as_str())
    }));
}

#[test]
fn sidecarless_parameter_edit_wins_without_a_timeline() {
    let (_, mut ir) = write(&scoped_cube());
    for scope in &mut ir.design.scopes {
        scope.roots.clear();
        scope.current.clear();
    }
    ir.design.containers.clear();
    let wire = serde_json::to_vec(&ir).expect("CADIR serializes");
    let saved: CadIr =
        cadmpeg_core::serde_erase::json::from_slice(&wire).expect("CADIR deserializes");
    let mut results = Vec::new();
    for mut target in [ir, saved] {
        target.design.parameters.retain(|parameter| {
            parameter
                .name
                .as_ref()
                .is_none_or(|name| name.as_str() != "Half")
        });
        let width = target
            .design
            .parameters
            .iter_mut()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "Width")
            })
            .expect("decoded width");
        width.definition = neutral(number(70.0, Some(UnitSymbol::Mm)));
        width.value = Some(ParameterValue::Number(crate::test_support::real(70.0)));
        let (report, decoded_ir, bytes) = write_bytes(&target);
        assert_length(&decoded_ir, "Width", "70 mm", 70.0);
        assert_length(&decoded_ir, "Half", "(Width / 2)", 30.0);
        results.push((bytes, report.losses));
    }
    assert!(
        results[0].0 == results[1].0,
        "direct and CADIR JSON output differ"
    );
    assert_eq!(results[0].1, results[1].1);
}

#[test]
fn a_native_record_takes_the_design_comment_and_keeps_its_record() {
    let (_, mut ir) = write(&scoped_cube());
    for scope in &mut ir.design.scopes {
        scope.roots.clear();
        scope.current.clear();
    }
    ir.design.containers.clear();
    let stored = f3d_native(&ir)
        .design_parameters
        .iter()
        .find(|parameter| parameter.name() == "Width")
        .expect("stored width")
        .record_index;
    let width = ir
        .design
        .parameters
        .iter_mut()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Width")
        })
        .expect("decoded width");
    let width_id = width.id.clone();
    width.comment = Some("overall width".into());
    width.display = Some(cadmpeg_ir::design::parameter::DimensionDisplay::Radius);
    width.definition = neutral(number(70.0, Some(UnitSymbol::Mm)));
    width.value = Some(ParameterValue::Number(crate::test_support::real(70.0)));
    let wire = serde_json::to_vec(&ir).expect("CADIR serializes");
    let saved: CadIr =
        cadmpeg_core::serde_erase::json::from_slice(&wire).expect("CADIR deserializes");
    let mut results = Vec::new();
    for target in [ir, saved] {
        let (report, decoded_ir, bytes) = write_bytes(&target);
        assert_length(&decoded_ir, "Width", "70 mm", 70.0);
        assert_length(&decoded_ir, "Half", "(Width / 2)", 30.0);
        let native = f3d_native(&decoded_ir);
        let width = native
            .design_parameters
            .iter()
            .find(|parameter| parameter.name() == "Width")
            .expect("written width");
        assert_eq!(width.record_index, stored);
        assert_eq!(width.comment(), Some("overall width"));
        let losses = report
            .losses
            .iter()
            .map(|loss| loss.message.clone())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            losses.contains(width_id.as_str()) && losses.contains("Radius"),
            "{losses}"
        );
        results.push((bytes, report.losses));
    }
    assert!(
        results[0].0 == results[1].0,
        "direct and CADIR JSON output differ"
    );
    assert_eq!(results[0].1, results[1].1);
}

#[test]
fn edited_design_parameters_replace_the_native_records() {
    let mut ir = scoped_cube();
    ir.design.parameters.retain(|parameter| {
        parameter
            .name
            .as_ref()
            .is_some_and(|name| name.as_str() == "Width")
    });
    ir.design.parameters[0].definition = neutral(number(70.0, Some(UnitSymbol::Mm)));
    ir.design.parameters[0].value = Some(ParameterValue::Number(crate::test_support::real(70.0)));
    let record = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat:design-parameter#0";
    // The design parameter restates the native record.
    ir.design.parameters[0].id = crate::ids::neutral_parameter_id_of(record, 700);
    f3d_native_mut(&mut ir).design_parameters.push(
        crate::records::parameters::DesignParameter::try_from(
            crate::records::parameters::DesignParameterDraft {
                id: record.into(),
                byte_offset: 0,
                class_tag: crate::records::references::DesignClassTag::try_from("305".to_owned())
                    .expect("class tag"),
                record_index: 700,
                source_ordinal: 0,
                source: crate::records::parameters::DesignParameterSource::User {
                    source_kind: cadmpeg_core::nonblank_literal!("User Parameter"),
                    family_discriminator: Some(crate::records::identity::Located {
                        value: crate::records::parameters::DesignParameterDiscriminator::Code0,
                        offset: 22,
                    }),
                },
                expression: "60 mm".into(),
                expression_offset: 36,
                source_kind_offset: 70,
                unit: Some(crate::records::identity::RecordedValue {
                    value: "mm".into(),
                    offset: 110,
                }),
                name: "Width".into(),
                name_offset: 120,
                evaluated_value: 6.0,
                evaluated_value_offset: 150,
            },
        )
        .expect("a native user parameter"),
    );
    let (report, decoded_ir) = write(&ir);
    assert_length(&decoded_ir, "Width", "70 mm", 70.0);
    assert_eq!(f3d_native(&decoded_ir).design_parameters.len(), 1);
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "export/native.records-omitted"),
        "{:#?}",
        report.losses
    );
}

/// The Design stream of a written archive, and the frame of the one record
/// of each type as its primary index bounds it.
struct DesignStream {
    bulk: Vec<u8>,
    meta: crate::metastream::MetaStream,
}

impl DesignStream {
    fn read(archive: &[u8]) -> Self {
        let mut zip = zip::ZipArchive::new(Cursor::new(archive)).expect("a ZIP archive");
        let folder = ["FusionDesignSegmentType1", "Design1"]
            .into_iter()
            .find(|folder| {
                zip.by_name(&format!(
                    "{}/{folder}/BulkStream.dat",
                    crate::manifest::GENERATED_DESIGN_ASSET_FOLDER
                ))
                .is_ok()
            })
            .expect("a Design segment");
        let mut entry = |name: &str| {
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(
                &mut zip
                    .by_name(&format!(
                        "{}/{folder}/{name}",
                        crate::manifest::GENERATED_DESIGN_ASSET_FOLDER
                    ))
                    .expect("the Design stream"),
                &mut bytes,
            )
            .expect("the entry reads");
            bytes
        };
        let bulk = entry("BulkStream.dat");
        let meta = crate::metastream::parse(&entry("MetaStream.dat"), "MetaStream.dat")
            .expect("the MetaStream parses");
        Self { bulk, meta }
    }

    /// The record index and frame of the one record of type `guid`.
    fn frame(&self, guid: &str) -> (u64, &[u8]) {
        let records = self
            .meta
            .types
            .iter()
            .filter(|row| row.type_guid.as_str().eq_ignore_ascii_case(guid))
            .flat_map(|row| row.entities.values().copied())
            .collect::<Vec<_>>();
        let [record] = records.as_slice() else {
            panic!("one record of type {guid}: {records:?}");
        };
        let position = self
            .meta
            .records
            .iter()
            .position(|entry| entry.entity_id == *record)
            .expect("a primary-index entry");
        let start = usize::try_from(self.meta.records[position].bulk_offset).expect("offset");
        let end = self
            .meta
            .records
            .get(position + 1)
            .map_or(self.bulk.len(), |next| {
                usize::try_from(next.bulk_offset).expect("offset")
            });
        (*record, &self.bulk[start..end])
    }
}

/// The length-prefixed UTF-16 text at `at` of `bytes`, and the offset after
/// it.
fn utf16_at(bytes: &[u8], at: usize) -> (String, usize) {
    let units = usize::try_from(u32_at(bytes, at)).expect("length");
    let end = at + 4 + 2 * units;
    let units = bytes[at + 4..end]
        .chunks(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    (String::from_utf16(&units).expect("UTF-16"), end)
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
}

#[test]
fn the_cube_is_one_base_feature_item_of_the_timeline() {
    let (report, ir) = write(&scoped_cube());
    let base_features = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Stored { bodies, .. } => Some(bodies),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [Some(bodies)] = base_features.as_slice() else {
        panic!("one Base Feature: {:#?}", ir.design.features)
    };
    assert_eq!(bodies.as_slice(), [ir.geometry.bodies[0].id.clone()]);
    let native = f3d_native(&ir);
    let [timeline] = native.design_feature_timelines.as_slice() else {
        panic!("one timeline");
    };
    assert_eq!(timeline.frame().items().len(), 1);
    assert!(!loss(&report, "export/record.residual-unavailable")
        .iter()
        .any(|message| message.contains("component aggregate")));
}

#[test]
fn the_history_is_one_insertion_state() {
    let (_, ir, bytes) = write_bytes(&scoped_cube());
    let histories = crate::test_support::history::with_state_children(&bytes, &ir);
    let [history] = histories.as_slice() else {
        panic!("one ASM history");
    };
    let preamble = history.preamble.expect("a history preamble");
    assert_eq!((preamble.stream_size, preamble.history_entry_count), (3, 1));
    let [head, root] = history.states() else {
        panic!("two states: {:#?}", history.states());
    };
    assert_eq!(
        (
            head.state_id,
            head.previous_ref,
            head.next_ref,
            head.node_index
        ),
        (3, None, Some(1), 0)
    );
    assert_eq!(
        (
            root.state_id,
            root.previous_ref,
            root.next_ref,
            root.node_index
        ),
        (2, Some(0), None, 1)
    );
    assert!(root.bulletin_boards.is_empty());
    let [board] = head.bulletin_boards.as_slice() else {
        panic!("one bulletin board");
    };
    assert_eq!((board.owner_ref, board.number), (0, 2));
    let inserted = board
        .changes
        .iter()
        .map(|change| (change.old_ref(), change.new_ref()))
        .collect::<Vec<_>>();
    let slots = i64::try_from(inserted.len()).expect("slot count");
    assert!(slots > 0);
    assert_eq!(
        inserted,
        (1..=slots)
            .map(|slot| (None, Some(slot)))
            .collect::<Vec<_>>()
    );
    assert!(crate::history::graph_is_coherent(history));
}

#[test]
fn every_base_feature_face_is_named_by_its_token() {
    let (_, ir) = write(&scoped_cube());
    let native = f3d_native(&ir);
    let mut tokens = native
        .persistent_subentity_tags
        .iter()
        .map(|tag| {
            assert_eq!(tag.design_references, [-300]);
            assert_eq!(tag.selector, 1);
            tag.token.as_str().to_owned()
        })
        .collect::<Vec<_>>();
    tokens.sort();
    assert_eq!(tokens, ["0", "1", "2", "3", "4", "5"]);
    let [link] = native.persistent_design_links.as_slice() else {
        panic!("one body name");
    };
    assert_eq!((link.design_id.as_str(), link.design_reference), ("300", 1));
}

#[test]
fn the_scope_is_the_result_body_form_with_its_item_tail() {
    let (_, _, bytes) = write_bytes(&scoped_cube());
    let stream = DesignStream::read(&bytes);
    let (scope, frame) = stream.frame("D7015B81-AB4D-4C89-BED7-AA4411E1964A");
    // One body: the kind at 169 + 52, the 78-byte tail, the paired header and
    // the 30-byte paired scope record.
    assert_eq!(frame.len(), 271 + 52 + 30);
    assert_eq!(u32_at(frame, 20), 2);
    assert_eq!(u32_at(frame, 161 + 52), 3);
    assert_eq!(u32_at(frame, 165 + 52), 12);
    let tail = &frame[193 + 52..271 + 52];
    assert_eq!(u32_at(tail, 0), 1);
    assert_eq!(&tail[16..19], [0, 0, 0]);
    assert_eq!(tail[30], 0);
    assert_eq!(u32_at(tail, 31), 2);
    assert_eq!((tail[62], tail[63], tail[64]), (1, 0, 0));
    assert_eq!(
        u64_at(frame, 271 + 52 + 7) & 0xffff_ffff,
        scope & 0xffff_ffff
    );
}

#[test]
fn the_persistent_id_table_maps_the_base_feature_identity() {
    let (_, _, bytes) = write_bytes(&scoped_cube());
    let stream = DesignStream::read(&bytes);
    let (scope, _) = stream.frame("D7015B81-AB4D-4C89-BED7-AA4411E1964A");
    let (_, table) = stream.frame("5D89B935-3F04-4CAB-81F5-E7B309E7E13F");
    assert_eq!(u32_at(table, 21), 1);
    assert_eq!(u64_at(table, 25), scope);
    assert_eq!((u32_at(table, 33), u64_at(table, 37)), (1, 300));
    assert_eq!(u32_at(table, 45), 1);
    assert_eq!((u64_at(table, 49), u64_at(table, 57)), (300, scope));
    assert_eq!(u32_at(table, 65), 0);
    let (_, origin) = stream.frame("2972A3B8-3627-49BC-8C3D-18707605EC44");
    assert_eq!(origin.len(), 115);
    assert_eq!(u32_at(origin, 23), 7);
    let planes = [71, 82, 93].map(|at| u64_at(origin, at + 1));
    assert_eq!([planes[1], planes[2]], [planes[0] + 1, planes[0] + 2]);
}

#[test]
fn the_parameter_tails_name_the_parameter_collection() {
    let (_, ir, bytes) = write_bytes(&scoped_cube());
    let stream = DesignStream::read(&bytes);
    let (collection, frame) = stream.frame("B0556F58-EE09-46A7-B18F-E296F48E5B13");
    let written = u32_at(frame, 46);
    assert_eq!(u32_at(frame, 30), written);
    assert_eq!(
        usize::try_from(written).expect("count"),
        f3d_native(&ir).design_parameters.len()
    );
    assert_eq!(
        frame.len(),
        61 + 11 * usize::try_from(written).expect("count")
    );
    assert!(collection > 0);
}

#[test]
fn a_document_with_no_body_writes_the_timeline_with_no_item() {
    let mut ir = scoped_cube();
    ir.geometry = cadmpeg_ir::document::Topology::default();
    ir.design.scopes[0].current[0].bodies.clear();
    let (report, decoded_ir) = write(&ir);
    assert!(decoded_ir.geometry.bodies.is_empty());
    assert_length(&decoded_ir, "Width", "60 mm", 60.0);
    let native = f3d_native(&decoded_ir);
    let [timeline] = native.design_feature_timelines.as_slice() else {
        panic!("one timeline");
    };
    assert!(timeline.frame().items().is_empty());
    assert!(native.asm_histories.is_empty());
    assert!(!loss(&report, "export/output.empty").is_empty());
    assert_eq!(loss(&report, "export/evaluation.missing").len(), 1);
}

#[test]
fn a_document_with_no_body_charges_the_fixed_clock_of_its_component_table_only() {
    let mut ir = scoped_cube();
    ir.geometry = cadmpeg_ir::document::Topology::default();
    ir.design.scopes[0].current[0].bodies.clear();
    let (report, _) = write(&ir);
    let note = residual_note(&report, "fixed-clock", "one fixed-clock note");
    assert!(
        note.contains("(component record-timestamp table)"),
        "{note}"
    );
    assert!(!note.contains("Base Feature"), "{note}");
}

#[test]
fn a_container_or_attribute_parameter_is_written_without_its_owner() {
    let mut ir = scoped_cube();
    let timeline = ContainerId::mint("test:design:container#timeline").expect("identity grammar");
    let attribute =
        cadmpeg_ir::ids::AttributeId::mint("test:model:attribute#mass").expect("identity grammar");
    let mut bound = parameter(
        "bound",
        "Bound",
        neutral(number(4.0, Some(UnitSymbol::Mm))),
        Some(4.0),
    );
    bound.owner = Some(ParameterOwner::Container(timeline.clone()));
    let mut linked = parameter(
        "linked",
        "Linked",
        neutral(number(7.0, Some(UnitSymbol::Mm))),
        Some(7.0),
    );
    linked.owner = Some(ParameterOwner::Attribute(attribute.clone()));
    ir.design.parameters.extend([bound, linked]);
    let (report, decoded_ir) = write(&ir);
    assert_length(&decoded_ir, "Bound", "4 mm", 4.0);
    assert_length(&decoded_ir, "Linked", "7 mm", 7.0);
    let unwritable = report
        .losses
        .iter()
        .filter(|loss| {
            loss.code.to_string() == "export/value.unwritable"
                && loss.message.contains("without their owners")
        })
        .collect::<Vec<_>>();
    assert_eq!(unwritable.len(), 1, "{:#?}", report.losses);
    assert_eq!(unwritable[0].severity, Severity::Warning);
    let message = &unwritable[0].message;
    assert!(
        message.contains(&format!(
            "{} (owner container {timeline})",
            parameter_id("bound")
        )),
        "{message}"
    );
    assert!(
        message.contains(&format!(
            "{} (owner attribute {attribute})",
            parameter_id("linked")
        )),
        "{message}"
    );
    assert!(!message.contains(parameter_id("d1").as_str()), "{message}");
    assert!(
        !message.contains(parameter_id("width").as_str()),
        "{message}"
    );
}

#[test]
fn the_timeline_is_written_without_its_folders_and_rollback() {
    let mut ir = scoped_cube();
    let timeline = ContainerId::mint("test:design:container#timeline").expect("identity grammar");
    let Container::Ordered {
        folders, rollback, ..
    } = &mut ir.design.containers[0]
    else {
        panic!("the fixture's timeline is ordered");
    };
    folders.push(Folder {
        name: Some("Setup".into()),
        first: 0,
        last: 1,
    });
    *rollback = Some(Rollback::Before(Member::Feature(
        FeatureId::mint(EXTRUDE).expect("identity grammar"),
    )));
    let (report, _) = write(&ir);
    let omitted = loss(
        &report,
        &F3dLossCode::WriterDesignRecordOmitted.kind().to_string(),
    );
    assert_eq!(omitted.len(), 1, "{:#?}", report.losses);
    assert!(
        omitted[0].contains(&format!("{timeline} folder `Setup` (members 0..=1)")),
        "{}",
        omitted[0]
    );
    assert!(
        omitted[0].contains(&format!("{timeline} rollback (before {EXTRUDE})")),
        "{}",
        omitted[0]
    );
}

#[test]
fn a_timeline_that_states_no_rollback_is_written_through_its_end() {
    let mut ir = scoped_cube();
    let timeline = ContainerId::mint("test:design:container#timeline").expect("identity grammar");
    let code = F3dLossCode::WriterRollbackAssumed.kind().to_string();
    let (report, _) = write(&ir);
    assert!(loss(&report, &code).is_empty(), "{:#?}", report.losses);
    let Container::Ordered { rollback, .. } = &mut ir.design.containers[0] else {
        panic!("the fixture's timeline is ordered");
    };
    *rollback = None;
    let (report, _) = write(&ir);
    let assumed = loss(&report, &code);
    assert_eq!(assumed.len(), 1, "{:#?}", report.losses);
    assert!(
        assumed[0].starts_with(&format!(
            "{timeline}: the document does not state the timeline's rollback"
        )),
        "{}",
        assumed[0]
    );
}

/// Add a design scope of a placed part to `ir`: its timeline holds a Hole
/// feature, and it owns the parameter `Depth`.
fn place_part_scope(ir: &mut CadIr) -> (ProductDefinitionId, ContainerId) {
    let part = ProductDefinitionId::mint("test:design:product#part").expect("identity grammar");
    let history =
        ContainerId::mint("test:design:container#part-timeline").expect("identity grammar");
    ir.design
        .features
        .push(feature(HOLE, OperationFamily::Hole));
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: history.clone(),
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(
            FeatureId::mint(HOLE).expect("identity grammar"),
        )],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    ir.design.scopes.push(DesignScope {
        definition: part.clone(),
        roots: vec![history.clone()],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::default(),
        unstated: None,
    });
    let mut depth = parameter(
        "depth",
        "Depth",
        neutral(number(8.0, Some(UnitSymbol::Mm))),
        Some(8.0),
    );
    depth.scope = part.clone();
    ir.design.parameters.push(depth);
    ir.model
        .occurrences
        .push(cadmpeg_ir::products::Occurrence::new(
            OccurrenceId::mint("test:model:occurrence#part").expect("identity grammar"),
            part.clone(),
            None,
        ));
    (part, history)
}

#[test]
fn a_placed_design_scope_is_charged_with_its_containers_features_and_parameters() {
    let mut ir = scoped_cube();
    let (part, history) = place_part_scope(&mut ir);
    let (report, decoded_ir) = write(&ir);
    assert_length(&decoded_ir, "Width", "60 mm", 60.0);
    assert!(decoded(&decoded_ir, "Depth").is_none());
    let omitted = loss(
        &report,
        &F3dLossCode::WriterDesignRecordOmitted.kind().to_string(),
    );
    assert!(
        omitted
            .iter()
            .any(|message| message.contains("design scope") && message.contains(part.as_str())),
        "{:#?}",
        report.losses
    );
    assert!(
        omitted
            .iter()
            .any(|message| message.contains("design container")
                && message.contains(history.as_str())
                && !message.contains("container#timeline")),
        "{:#?}",
        report.losses
    );
    assert!(
        loss(&report, "export/evaluation.missing")
            .iter()
            .any(|message| message.contains(&format!("{HOLE} (design scope of {part})"))),
        "{:#?}",
        report.losses
    );
    let depth = parameter_id("depth");
    let parameters = loss(
        &report,
        &F3dLossCode::WriterParameterOmitted.kind().to_string(),
    );
    assert!(
        parameters.iter().any(
            |message| message.contains(&format!("{depth} (definition {part})"))
                && !message.contains(parameter_id("width").as_str())
        ),
        "{:#?}",
        report.losses
    );
}

#[test]
fn the_root_scopes_configuration_arrangements_and_occurrence_states_are_charged() {
    let mut ir = scoped_cube();
    let configuration =
        ConfigurationId::mint("test:design:configuration#long").expect("identity grammar");
    let arrangement =
        ArrangementId::mint("test:design:arrangement#open").expect("identity grammar");
    let occurrence = OccurrenceId::mint("test:model:occurrence#part").expect("identity grammar");
    let scope = &mut ir.design.scopes[0];
    scope.active_configuration = Some(configuration.clone());
    scope.active_arrangements.insert(arrangement.clone());
    scope.occurrences.insert(
        occurrence.clone(),
        OccurrenceDesign {
            configuration: None,
            arrangements: Vec::new(),
            grounded: Some(true),
            flexible: None,
            parameters: BTreeMap::new(),
        },
    );
    let (report, _) = write(&ir);
    let omitted = loss(
        &report,
        &F3dLossCode::WriterDesignRecordOmitted.kind().to_string(),
    );
    let root = root();
    for value in [
        format!("{root} active arrangement {arrangement}"),
        format!("{root} design state of occurrence {occurrence}"),
    ] {
        assert!(
            omitted.iter().any(|message| message.contains(&value)),
            "{value}: {:#?}",
            report.losses
        );
    }
    assert!(
        loss(&report, "export/value.unwritable")
            .iter()
            .any(|message| message.contains(configuration.as_str())),
        "{:#?}",
        report.losses
    );
    assert!(
        omitted
            .iter()
            .all(|message| !message.contains(configuration.as_str())),
        "{:#?}",
        report.losses
    );
}

#[test]
fn a_stale_current_state_and_its_pose_are_charged() {
    let mut ir = scoped_cube();
    let occurrence = OccurrenceId::mint("test:model:occurrence#pin").expect("identity grammar");
    let state = &mut ir.design.scopes[0].current[0];
    state.status = EvaluationStatus::Stale;
    state.poses.insert(
        OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(occurrence.clone()),
            configuration: None,
        }]),
        Transform::identity(),
    );
    let (report, _) = write(&ir);
    let root = root();
    let stale = format!("{root} current state after {EXTRUDE} (stale)");
    assert!(
        loss(&report, "export/evaluation.stale")
            .iter()
            .any(|message| message.contains(&stale)),
        "{:#?}",
        report.losses
    );
    let pose = format!("{root} pose of `{occurrence}` in the current state after {EXTRUDE}");
    assert!(
        loss(
            &report,
            &F3dLossCode::WriterDesignRecordOmitted.kind().to_string()
        )
        .iter()
        .any(|message| message.contains(&pose)),
        "{:#?}",
        report.losses
    );
}

#[test]
fn a_stale_and_a_current_evaluation_are_each_charged_once_by_name() {
    let mut ir = scoped_cube();
    let timeline = ContainerId::mint("test:design:container#timeline").expect("identity grammar");
    let stale = EvaluationId::mint("test:design:evaluation#tool").expect("identity grammar");
    let current = EvaluationId::mint("test:design:evaluation#start").expect("identity grammar");
    ir.design.evaluations.extend([
        Evaluation {
            id: stale.clone(),
            scope: root(),
            configuration: None,
            of: Evaluated::Tool(FeatureId::mint(EXTRUDE).expect("identity grammar")),
            status: EvaluationStatus::Stale,
            content: None,
            native_ref: None,
        },
        Evaluation {
            id: current.clone(),
            scope: root(),
            configuration: None,
            of: Evaluated::State(Position::Start(timeline.clone())),
            status: EvaluationStatus::Current,
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta::default(),
            }),
            native_ref: None,
        },
    ]);
    let root = root();
    let stale = format!("{stale}: {root} tool body of {EXTRUDE} (stale)");
    let current = format!("{current}: {root} state at the start of {timeline}");
    for dropped in [false, true] {
        super::FAIL_NEXT_PLAN.with(|fail| fail.set(u32::from(dropped)));
        let (report, _) = write(&ir);
        assert!(
            loss(&report, "export/evaluation.stale")
                .iter()
                .any(|message| message.contains(&stale)),
            "dropped {dropped}: {:#?}",
            report.losses
        );
        assert!(
            loss(
                &report,
                &F3dLossCode::WriterDesignRecordOmitted.kind().to_string()
            )
            .iter()
            .any(|message| message.contains("evaluation") && message.contains(&current)),
            "dropped {dropped}: {:#?}",
            report.losses
        );
        let charged_by_name = [
            "design.scopes",
            "design.containers",
            "design.features",
            "design.parameters",
            "design.evaluations",
        ];
        assert!(
            !loss(&report, "export/arena.omitted").iter().any(|message| {
                charged_by_name
                    .iter()
                    .any(|arena| message.contains(&format!("`{arena}`")))
            }),
            "dropped {dropped}: {:#?}",
            report.losses
        );
    }
}

#[test]
fn an_integer_parameter_is_written_as_a_real_with_a_note() {
    let mut ir = scoped_cube();
    let mut count = parameter("count", "Count", neutral(number(4.0, None)), None);
    count.kind = Some(ValueKind::Integer);
    count.value = Some(ParameterValue::Integer(4));
    ir.design.parameters.push(count);
    let (report, decoded_ir) = write(&ir);
    assert!(decoded_ir
        .design
        .parameters
        .iter()
        .any(|parameter| parameter
            .name
            .as_ref()
            .is_some_and(|name| name.as_str() == "Count")));
    let notes = report
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::WriterIntegerAsReal.kind())
        .collect::<Vec<_>>();
    assert_eq!(notes.len(), 1, "{:#?}", report.losses);
    assert_eq!(notes[0].severity, Severity::Info);
    assert!(notes[0].message.contains(parameter_id("count").as_str()));
    assert!(!notes[0].message.contains(parameter_id("width").as_str()));
}

#[test]
fn a_parameter_display_flag_and_unstated_body_visibility_are_charged() {
    let mut ir = scoped_cube();
    ir.design.parameters[0].display =
        Some(cadmpeg_ir::design::parameter::DimensionDisplay::Diameter);
    ir.geometry.bodies[0].visible = None;
    let body = ir.geometry.bodies[0].id.to_string();
    let param = ir.design.parameters[0].id.to_string();
    let (report, _) = write(&ir);
    let unwritable = loss(&report, "export/value.unwritable");
    assert!(
        unwritable
            .iter()
            .any(|message| message.contains("display") && message.contains(&param)),
        "{:#?}",
        report.losses
    );
    assert!(
        unwritable
            .iter()
            .any(|message| message.contains("visible") && message.contains(&body)),
        "{:#?}",
        report.losses
    );
}

#[test]
fn a_hidden_body_of_a_base_feature_design_is_charged_as_written_visible() {
    let mut ir = scoped_cube();
    let body = ir.geometry.bodies[0].id.to_string();
    for (visible, charged) in [(Some(false), true), (Some(true), false)] {
        ir.geometry.bodies[0].visible = visible;
        let (report, _) = write(&ir);
        let named = loss(&report, "export/value.unwritable")
            .into_iter()
            .any(|message| message.contains("as visible") && message.contains(&body));
        assert_eq!(named, charged, "{visible:?}: {:#?}", report.losses);
    }
}

mod configurations;
/// A Base Feature design written beside native B-rep records checks a body
/// visibility against the key its body has before the history stream keys
/// the bodies from `0`.
#[test]
fn a_base_feature_design_checks_a_body_visibility_before_it_rekeys_the_bodies() {
    let mut ir = scoped_cube();
    ir.geometry.bodies[0].visible = Some(true);
    let body = ir.geometry.bodies[0].id.clone();
    f3d_native_mut(&mut ir).body_visibilities =
        vec![crate::records::bodies::BodyVisibility::try_from(
            crate::records::bodies::BodyVisibilityWire {
                id: "f3d:design:body-visibility#1".into(),
                body,
                stream: "FusionAssetName[Active]/Design1/BulkStream.dat".into(),
                byte_offset: 0,
                asm_body_key_offset: 0,
                asm_body_key: 1,
                entity_suffix: 42,
                browser_node_entity: 43,
                visible: true,
                display: None,
            },
        )
        .unwrap()];
    let mut bytes = Cursor::new(Vec::new());
    super::super::attempt(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &ir,
        &super::super::AttemptForm {
            write_design: false,
            write_neutral: true,
            missing_states: MissingStateForm::GeometryTrue,
            fallback: &super::Fallback::default(),
            dropped: &super::super::reduce::DroppedRecords::default(),
            rebased: None,
            configuration_source: &super::configurations::Source::default(),
        },
        &mut bytes,
    )
    .expect("the Base Feature design is written with the native visibility");
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(bytes.into_inner()),
            &DecodeOptions::default(),
        )
        .expect("the written file decodes");
    assert!(!decoded.ir().design.features.is_empty());
}

mod dimensions;
mod extrude;
mod planes;
mod revolve;
mod roster;
mod sketch;
