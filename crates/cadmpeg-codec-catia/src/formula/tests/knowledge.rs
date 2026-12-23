// SPDX-License-Identifier: Apache-2.0
//! Parameter sets, rules, checks, equivalences, and design tables of synthetic
//! CATPart streams (`catia.md` §7.3.5).

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::configuration::ParameterOverride;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::program::{ProgramBody, Statement};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Unstated;

use super::super::{
    native_flag, native_integer, native_option, native_text, text_value, transfer_parameters,
};
use crate::decode::ModelingGraphScope;
use crate::loss::CatiaLossCode;
use crate::native::named_records::NamedRecords;
use crate::native::CatiaNative;
use crate::test_support::test_formula::{Field, FormulaStream, Stored};
use crate::test_support::test_parameters::{inputs, name, text};
use crate::CatiaCodec;

fn decode(stream: FormulaStream) -> DecodeResult {
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(stream.finish()), &DecodeOptions::default())
        .expect("decode a synthetic part");
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the part")
        .is_ok());
    decoded
}

fn charges(decoded: &DecodeResult, code: CatiaLossCode) -> bool {
    decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
}

fn parameter<'d>(decoded: &'d DecodeResult, stated: &str) -> &'d DesignParameter {
    let mut named = decoded
        .ir()
        .design
        .parameters
        .iter()
        .filter(|parameter| name(parameter) == stated);
    let parameter = named.next().expect("a named parameter");
    assert!(named.next().is_none(), "one parameter {stated}");
    parameter
}

/// Whether `parameter` states `option`.
fn states(parameter: &DesignParameter, option: Option<(CodecName, NativeOption)>) -> bool {
    let (name, value) = option.expect("a native option");
    parameter.native_options.get(&name) == Some(&value)
}

fn number(value: f64) -> ParameterValue {
    ParameterValue::Number(FiniteReal::new(value).unwrap())
}

#[test]
fn a_parameter_set_admits_each_value_with_its_stated_name_and_permitted_values() {
    let mut stream = FormulaStream::new();
    stream.record(
        ("ParameterSet", "ParameterSet"),
        &[("Components", Field::List(&[2, 3, 4]))],
        &[("CkeAliasName", Stored::Text("Sizes"))],
    );
    stream.quantity(
        ("LENGTH", "LENGTH"),
        8.0,
        &[
            ("name", Stored::Text("Bore")),
            ("ListOfValues", Stored::Reals(&[6.0, 8.0])),
        ],
    );
    stream.string(
        "Grade",
        "B",
        &[("ListOfValues", Stored::Texts(&["A", "B"]))],
    );
    stream.quantity(("VOLTAGE", "Supply"), 24.0, &[]);
    let decoded = decode(stream);

    assert_eq!(decoded.ir().design.parameters.len(), 3);
    let bore = parameter(&decoded, "Bore");
    assert_eq!(bore.value, Some(number(8.0)));
    assert!(bore.owner.is_none());
    assert!(states(bore, native_text("parameter_set", "Sizes")));
    let grade = parameter(&decoded, "Grade");
    assert_eq!(grade.value, Some(ParameterValue::Text("B".to_owned())));
    let texts = ["A", "B"].map(|text| text_value(text).unwrap()).to_vec();
    assert!(states(
        grade,
        native_option("permitted_values", NativeOption::List(texts))
    ));
    let supply = parameter(&decoded, "Supply");
    assert_eq!(supply.value, Some(number(24.0)));
    assert!(
        matches!(&supply.kind, Some(ValueKind::Native(kind)) if kind.as_str() == "catia:VOLTAGE")
    );
    assert!(charges(
        &decoded,
        CatiaLossCode::HistoryParameterDomainsNative
    ));
    assert!(charges(
        &decoded,
        CatiaLossCode::HistoryParameterQuantityNative
    ));
}

/// A rule of `class` with the text `body`, its input `Width` at 8 mm and its
/// output `Wall` at `wall` mm.
fn rule(class: &str, body: &str, wall: f64) -> DecodeResult {
    let mut stream = FormulaStream::new();
    stream.record(
        (class, "Wall size"),
        &[
            ("expression", Field::Entity(2)),
            ("paramin", Field::List(&[3])),
            ("paramout", Field::List(&[4])),
        ],
        &[],
    );
    stream.text(
        "Program",
        body,
        "(#2_ : #Out LENGTH,#1_ : #In LENGTH) : VoidType",
    );
    stream.quantity(("LENGTH", "Width"), 8.0, &[]);
    stream.quantity(("LENGTH", "Wall"), wall, &[]);
    decode(stream)
}

const SIZES: &str = "if #1_ > 5mm { #2_ = 4mm } else { #2_ = 2mm }";

#[test]
fn a_rule_is_a_program_that_assigns_its_outputs() {
    let decoded = rule("RelationExpPg", SIZES, 4.0);
    let [program] = decoded.ir().design.programs.as_slice() else {
        panic!("one program");
    };
    assert_eq!(
        program
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("Wall size")
    );
    assert_eq!(
        cadmpeg_test_support::wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_UNREFERENCED_RELATION_EXPRESSION_COUNT.as_str(),
        ),
        0
    );
    let ProgramBody::Neutral(statements) = &program.body else {
        panic!("neutral statements: {:?}", program.body);
    };
    assert!(matches!(statements.as_slice(), [Statement::If { .. }]));
    let wall = parameter(&decoded, "Wall");
    assert_eq!(
        wall.definition,
        ParameterDefinition::Assigned(program.id.clone())
    );
    assert_eq!(wall.value, Some(number(4.0)));
    for code in [
        CatiaLossCode::HistoryRulesUntransferred,
        CatiaLossCode::HistoryRulesUnchecked,
        CatiaLossCode::HistoryLawsAsPrograms,
    ] {
        assert!(!charges(&decoded, code), "{code:?}");
    }
}

#[test]
fn a_rule_that_contradicts_a_stored_output_does_not_transfer() {
    let decoded = rule("RelationExpPg", SIZES, 3.0);
    assert!(decoded.ir().design.programs.is_empty());
    let wall = parameter(&decoded, "Wall");
    assert_eq!(wall.value, Some(number(3.0)));
    assert!(matches!(
        wall.definition,
        ParameterDefinition::Expression(_)
    ));
    assert!(charges(&decoded, CatiaLossCode::HistoryRulesUntransferred));
}

#[test]
fn a_rule_with_a_message_keeps_its_text() {
    let body = "{ #2_ = 4mm Message(\"Wall set.\") }";
    let decoded = rule("RelationExpPg", body, 4.0);
    let [program] = decoded.ir().design.programs.as_slice() else {
        panic!("one program");
    };
    assert!(matches!(program.body, ProgramBody::Source { .. }));
    assert_eq!(
        parameter(&decoded, "Wall").definition,
        ParameterDefinition::Assigned(program.id.clone())
    );
}

#[test]
fn a_law_is_a_program_over_its_formal_input() {
    let decoded = rule("CkeLaw", "#2_ = #1_ / 2", 4.0);
    assert_eq!(decoded.ir().design.programs.len(), 1);
    assert!(charges(&decoded, CatiaLossCode::HistoryLawsAsPrograms));
}

#[test]
fn a_check_is_a_boolean_parameter_that_holds_its_predicate() {
    let check = |result| {
        let mut stream = FormulaStream::new();
        stream.record(
            ("RelationExpCtr", "RelationExpCtr"),
            &[
                ("expression", Field::Entity(2)),
                ("paramin", Field::List(&[3])),
                ("result", Field::Entity(4)),
                ("paramout", Field::Entity(0)),
                ("sever", Field::Entity(5)),
                ("warning", Field::Entity(6)),
            ],
            &[("CkeAliasName", Stored::Text("Wide"))],
        );
        stream.text("Check", "#1_ > 5mm", "(#1_ : #In LENGTH) : Boolean");
        stream.quantity(("LENGTH", "Width"), 8.0, &[]);
        stream.flag("Result", result);
        stream.parameter("Integer", "Severity", Some(1.0), &[0xfe]);
        stream.string("Message", "Too narrow.", &[]);
        decode(stream)
    };
    let decoded = check(true);
    let wide = parameter(&decoded, "Wide");
    assert_eq!(wide.value, Some(ParameterValue::Boolean(true)));
    assert_eq!(text(wide), "$0 > 5[mm]");
    assert_eq!(inputs(wide), [parameter(&decoded, "Width").id.clone()]);
    assert!(states(wide, native_integer("check_severity", 1)));
    assert!(states(wide, native_text("check_message", "Too narrow.")));
    assert!(charges(&decoded, CatiaLossCode::HistoryChecksAsParameters));
    // A null entity is no parameter of another document.
    assert!(!charges(
        &decoded,
        CatiaLossCode::HistoryExternalParameterUnlinked
    ));

    let contradicted = check(false);
    assert!(charges(
        &contradicted,
        CatiaLossCode::HistoryFormulasUntransferred
    ));
}

#[test]
fn an_equivalence_drives_each_output_by_its_value() {
    let mut stream = FormulaStream::new();
    stream.record(
        ("EquivalentDimensions", "EquivalentDimensions"),
        &[
            ("value", Field::Entity(2)),
            ("paramout", Field::List(&[3, 4])),
        ],
        &[],
    );
    for name in ["Common", "Left", "Right"] {
        stream.quantity(("LENGTH", name), 5.0, &[]);
    }
    let decoded = decode(stream);
    let common = parameter(&decoded, "Common").id.clone();
    for name in ["Left", "Right"] {
        assert_eq!(
            inputs(parameter(&decoded, name)).as_slice(),
            std::slice::from_ref(&common)
        );
    }
    assert!(!charges(
        &decoded,
        CatiaLossCode::HistoryFormulasUntransferred
    ));
}

/// A design table that binds `Width` at 8 mm and `Count` at 4, with `row` in
/// force.
fn table(row: u8) -> DecodeResult {
    let mut stream = FormulaStream::new();
    stream.record(
        ("DesignTable", "DesignTable"),
        &[
            ("sheet", Field::Entity(2)),
            ("paramout", Field::List(&[3, 4])),
        ],
        &[
            ("associations", Stored::Texts(&["Width", "Count"])),
            ("configrow", Stored::Integer(row)),
        ],
    );
    stream.record(
        ("DTSheet", "DTSheet"),
        &[],
        &[
            (
                "sheetCopy",
                Stored::Texts(&["Width (mm)", "Count", "7,5", "3", "8", "4"]),
            ),
            ("columnsNb", Stored::Integer(2)),
            ("rowsNb", Stored::Integer(3)),
        ],
    );
    stream.quantity(("LENGTH", "Width"), 8.0, &[]);
    stream.parameter("Integer", "Count", Some(4.0), &[0xfe]);
    decode(stream)
}

#[test]
fn a_design_table_states_one_configuration_for_each_row() {
    let decoded = table(2);
    let design = &decoded.ir().design;
    let [first, second] = design.configurations.as_slice() else {
        panic!("two configurations");
    };
    let [scope] = design.scopes.as_slice() else {
        panic!("one scope");
    };
    assert_eq!(scope.active_configuration.as_ref(), Some(&second.id));
    assert!(second.overrides.parameters.is_empty());
    let value = |stated: &str| {
        first
            .overrides
            .parameters
            .get(&parameter(&decoded, stated).id)
            .and_then(|cell: &ParameterOverride| cell.value.clone())
    };
    assert_eq!(value("Width"), Some(number(7.5)));
    assert_eq!(value("Count"), Some(ParameterValue::Integer(3)));
    for row in [first, second] {
        assert_ne!(row.unstated, Some(Unstated::Members));
    }
    assert!(states(
        parameter(&decoded, "Width"),
        native_text("design_table_column", "Width")
    ));
    assert!(charges(&decoded, CatiaLossCode::DesignTableRowsAssumed));
    assert!(!charges(&decoded, CatiaLossCode::DesignTableRowsUnstated));
}

#[test]
fn a_design_table_whose_row_contradicts_a_stored_value_states_no_configuration() {
    let decoded = table(1);
    assert!(decoded.ir().design.configurations.is_empty());
    assert_eq!(parameter(&decoded, "Width").value, Some(number(8.0)));
    assert!(charges(&decoded, CatiaLossCode::DesignTableRowsUnstated));
}

#[test]
fn a_reaction_has_no_neutral_record() {
    let mut stream = FormulaStream::new();
    stream.record(("kweReaction", "kweReaction"), &[], &[]);
    let decoded = decode(stream);
    assert!(charges(
        &decoded,
        CatiaLossCode::HistoryKnowledgeObjectsNative
    ));
}

fn external_count(decoded: &DecodeResult) -> Option<&str> {
    let code = CatiaLossCode::HistoryExternalParameterUnlinked.kind();
    let mut losses = decoded.report().losses.iter();
    let loss = losses.find(|loss| loss.code == code)?;
    Some(loss.message.as_str())
}

fn assert_external(decoded: &DecodeResult, [formulas, relations, values]: [usize; 3]) {
    let message = external_count(decoded).expect("a loss for the other document");
    for count in [
        format!("{formulas} formula(s)"),
        format!("{relations} other relation(s)"),
        format!("{values} value(s)"),
    ] {
        assert!(message.contains(&count), "{count}: {message}");
    }
}

fn has_parameter(decoded: &DecodeResult, stated: &str) -> bool {
    let mut parameters = decoded.ir().design.parameters.iter();
    parameters.any(|parameter| name(parameter) == stated)
}

/// The number after the descriptor of the input is zero, or the identity of
/// the local value `Width`, which the rule does not read.
#[test]
fn a_rule_that_reads_a_parameter_of_another_document_is_counted() {
    for number in [0, 3] {
        let mut stream = FormulaStream::new();
        stream.record(
            ("RelationExpPg", "Wall size"),
            &[
                ("expression", Field::Entity(2)),
                ("paramin", Field::LinkedList(number)),
                ("paramout", Field::List(&[4])),
            ],
            &[],
        );
        stream.text(
            "Program",
            SIZES,
            "(#2_ : #Out LENGTH,#1_ : #In LENGTH) : VoidType",
        );
        stream.quantity(("LENGTH", "Width"), 8.0, &[]);
        stream.quantity(("LENGTH", "Wall"), 4.0, &[]);
        let decoded = decode(stream);
        assert_external(&decoded, [0, 1, 0]);
        assert!(!has_parameter(&decoded, "Width"));
        let [program] = decoded.ir().design.programs.as_slice() else {
            panic!("one program");
        };
        assert!(matches!(program.body, ProgramBody::Source { .. }));
        assert_eq!(
            parameter(&decoded, "Wall").definition,
            ParameterDefinition::Assigned(program.id.clone())
        );
    }
}

/// The number after the descriptor is zero, or the identity of a local value
/// of the same quantity and size.
#[test]
fn an_equivalence_with_a_parameter_of_another_document_is_counted() {
    for number in [0, 3] {
        for (value, outputs, count) in [
            (Field::Linked(number), Field::List(&[2, 4]), 2),
            (Field::Entity(2), Field::LinkedList(number), 1),
        ] {
            let mut stream = FormulaStream::new();
            stream.record(
                ("EquivalentDimensions", "EquivalentDimensions"),
                &[("value", value), ("paramout", outputs)],
                &[],
            );
            for name in ["Common", "Left", "Right"] {
                stream.quantity(("LENGTH", name), 5.0, &[]);
            }
            let decoded = decode(stream);
            assert_external(&decoded, [count, 0, 0]);
            assert!(!has_parameter(&decoded, "Left"));
            for parameter in &decoded.ir().design.parameters {
                assert!(inputs(parameter).is_empty());
            }
            assert!(!charges(
                &decoded,
                CatiaLossCode::HistoryFormulasUntransferred
            ));
        }
    }
}

#[test]
fn a_design_table_that_binds_a_parameter_of_another_document_is_counted() {
    for number in [0, 3] {
        let mut stream = FormulaStream::new();
        stream.record(
            ("DesignTable", "DesignTable"),
            &[
                ("sheet", Field::Entity(2)),
                ("paramout", Field::LinkedList(number)),
            ],
            &[
                ("associations", Stored::Texts(&["Width"])),
                ("configrow", Stored::Integer(1)),
            ],
        );
        stream.record(
            ("DTSheet", "DTSheet"),
            &[],
            &[
                ("sheetCopy", Stored::Texts(&["Width (mm)", "8"])),
                ("columnsNb", Stored::Integer(1)),
                ("rowsNb", Stored::Integer(2)),
            ],
        );
        stream.quantity(("LENGTH", "Width"), 8.0, &[]);
        let decoded = decode(stream);
        assert_external(&decoded, [0, 1, 0]);
        assert!(!has_parameter(&decoded, "Width"));
        assert!(decoded.ir().design.configurations.is_empty());
        assert!(charges(&decoded, CatiaLossCode::DesignTableRowsUnstated));
    }
}

/// A member of a set of external parameters, and a value that has a link to a
/// parameter in a set of another kind.
#[test]
fn a_value_that_repeats_a_parameter_of_another_document_is_counted() {
    for (set, linked, external) in [
        ("ExternalParameterSet", false, true),
        ("ParameterSet", true, true),
        ("ParameterSet", false, false),
    ] {
        let mut stream = FormulaStream::new();
        stream.record(
            ("ParameterSet", set),
            &[("Components", Field::List(&[2]))],
            &[],
        );
        let link = stream.field("RefRefLink");
        let payload: &[u8] = if linked { &[link, 0x81, 0xfe] } else { &[0xfe] };
        stream.parameter("LENGTH", "Pitch", Some(5.0), payload);
        let decoded = decode(stream);
        let pitch = parameter(&decoded, "Pitch");
        assert_eq!(pitch.value, Some(number(5.0)));
        assert_eq!(states(pitch, native_flag("external")), external);
        assert_eq!(external_count(&decoded).is_some(), external);
        if external {
            assert_external(&decoded, [0, 0, 1]);
        }
    }
}

#[test]
fn a_set_member_of_an_unknown_type_transfers() {
    let mut stream = FormulaStream::new();
    stream.record(
        ("ParameterSet", "ParameterSet"),
        &[("Components", Field::List(&[2, 3]))],
        &[],
    );
    stream.parameter("VOLTAGE", "Supply", None, &[0xfe]);
    stream.typed_text(("Section", "Profile"), "Angle", &[]);
    let decoded = decode(stream);
    let supply = parameter(&decoded, "Supply");
    assert!(
        matches!(&supply.kind, Some(ValueKind::Native(kind)) if kind.as_str() == "catia:VOLTAGE")
    );
    assert_eq!(supply.value, None);
    let profile = parameter(&decoded, "Profile");
    assert_eq!(profile.kind, Some(ValueKind::Text));
    assert_eq!(
        profile.value,
        Some(ParameterValue::Text("Angle".to_owned()))
    );
    assert!(charges(
        &decoded,
        CatiaLossCode::HistoryParameterValueUnread
    ));
}

/// The table finds the output of the rule admitted, and does not replace its
/// definition.
#[test]
fn an_output_of_a_rule_keeps_its_program_where_a_table_binds_it() {
    let mut stream = FormulaStream::new();
    stream.record(
        ("RelationExpPg", "Supply size"),
        &[
            ("expression", Field::Entity(2)),
            ("paramin", Field::List(&[3])),
            ("paramout", Field::List(&[4])),
        ],
        &[],
    );
    stream.text(
        "Program",
        "#2_ = #1_",
        "(#2_ : #Out VOLTAGE,#1_ : #In VOLTAGE) : VoidType",
    );
    stream.quantity(("VOLTAGE", "Source"), 24.0, &[]);
    stream.quantity(("VOLTAGE", "Supply"), 24.0, &[]);
    stream.record(
        ("ParameterSet", "ParameterSet"),
        &[("Components", Field::List(&[3, 4]))],
        &[],
    );
    stream.record(
        ("DesignTable", "DesignTable"),
        &[("paramout", Field::List(&[4]))],
        &[("associations", Stored::Texts(&["Supply"]))],
    );
    let decoded = decode(stream);
    let [program] = decoded.ir().design.programs.as_slice() else {
        panic!("one program");
    };
    let supply = parameter(&decoded, "Supply");
    assert_eq!(
        supply.definition,
        ParameterDefinition::Assigned(program.id.clone())
    );
    assert_eq!(supply.value, Some(number(24.0)));
    assert!(states(supply, native_text("design_table_column", "Supply")));
}

/// The operation that the limits refuse in the transfer of the parameters.
fn refused(stream: FormulaStream, entities: u64, retained: u64) -> Option<&'static str> {
    let data = stream.finish();
    let native = CatiaNative::decode(&data);
    let named = NamedRecords::new(&data, &native);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = entities;
    policy.limits.max_retained_bytes = retained;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    match transfer_parameters(&ctx, &named, &native, &ModelingGraphScope::Unscoped, None) {
        Ok(_) => None,
        Err(CodecError::ResourceLimit(limit)) => Some(limit.operation),
        Err(other) => panic!("no refused charge: {other}"),
    }
}

/// `count` columns bind one parameter each and read one column of a sheet with
/// 60 rows.
#[test]
fn the_cells_that_the_columns_of_a_table_read_are_charged() {
    let table = |count: u8| {
        let mut stream = FormulaStream::new();
        let outputs = (3..).take(count.into()).collect::<Vec<u8>>();
        stream.record(
            ("DesignTable", "DesignTable"),
            &[
                ("sheet", Field::Entity(2)),
                ("paramout", Field::List(&outputs)),
            ],
            &[
                (
                    "associations",
                    Stored::Texts(&vec!["Width"; usize::from(count)]),
                ),
                ("configrow", Stored::Integer(1)),
            ],
        );
        let mut cells = vec!["8"; 61];
        cells[0] = "Width";
        stream.record(
            ("DTSheet", "DTSheet"),
            &[],
            &[
                ("sheetCopy", Stored::Texts(&cells)),
                ("columnsNb", Stored::Integer(1)),
                ("rowsNb", Stored::Integer(61)),
            ],
        );
        for _ in 0..count {
            stream.quantity(("LENGTH", "Width"), 8.0, &[]);
        }
        stream
    };
    assert_eq!(refused(table(1), 500, 1000), None);
    assert_eq!(
        refused(table(30), 500, 1_000_000),
        Some("read CATIA design table rows")
    );
    assert_eq!(
        refused(table(30), 10_000, 1000),
        Some("read CATIA design table cell text")
    );
}

/// Each of 30 relations selects one text that has no reading.
#[test]
fn the_text_of_each_relation_is_charged_before_it_is_read() {
    const UNREAD: &str = "?";
    let source = UNREAD.repeat(200);
    for (class, text, signature, operation) in [
        (
            "RelationExpPg",
            "Program",
            "(#1_ : #In LENGTH) : VoidType",
            "retain CATIA rule text",
        ),
        (
            "RelationExpCtr",
            "Check",
            "(#1_ : #In LENGTH) : Boolean",
            "retain CATIA formula output expression",
        ),
        (
            "RelationExpFct",
            "Formula",
            "(#1_ : #In LENGTH) : LENGTH",
            "retain CATIA formula output expression",
        ),
    ] {
        let relations = |count: u8| {
            let mut stream = FormulaStream::new();
            stream.text(text, &source, signature);
            stream.quantity(("LENGTH", "Width"), 8.0, &[]);
            stream.quantity(("LENGTH", "Wall"), 8.0, &[]);
            for _ in 0..count {
                stream.record(
                    (class, class),
                    &[
                        ("expression", Field::Entity(1)),
                        ("paramin", Field::List(&[2])),
                        ("paramout", Field::List(&[3])),
                    ],
                    &[],
                );
            }
            stream
        };
        assert_eq!(refused(relations(1), 10_000, 2000), None, "{class}");
        assert_eq!(
            refused(relations(30), 10_000, 2000),
            Some(operation),
            "{class}"
        );
    }
}

#[test]
fn tolerance_transfers_deviations_and_keeps_other_values_native() {
    use cadmpeg_ir::design::parameter::{Deviations, Tolerance};

    let mut stream = FormulaStream::new();
    stream.record(
        ("ParameterSet", "ParameterSet"),
        &[("Components", Field::List(&[2, 3, 4, 5, 6, 7, 8, 9]))],
        &[("CkeAliasName", Stored::Text("Toleranced"))],
    );
    stream.quantity(
        ("LENGTH", "LENGTH"),
        22.225,
        &[
            ("name", Stored::Text("Radius")),
            ("Tolerance", Stored::Reals(&[-0.05, 0.05])),
        ],
    );
    stream.quantity(
        ("ANGLE", "ANGLE"),
        82.0,
        &[
            ("name", Stored::Text("Swing")),
            ("Tolerance", Stored::Reals(&[-1.0, 2.0])),
        ],
    );
    stream.quantity(
        ("LENGTH", "LENGTH"),
        10.0,
        &[
            ("name", Stored::Text("Zero")),
            ("Tolerance", Stored::Reals(&[0.0, 0.0])),
        ],
    );
    stream.quantity(
        ("LENGTH", "LENGTH"),
        11.5,
        &[
            ("name", Stored::Text("Reversed")),
            ("Tolerance", Stored::Reals(&[0.1, -0.1])),
        ],
    );
    stream.quantity(
        ("LENGTH", "LENGTH"),
        12.0,
        &[
            ("name", Stored::Text("Equal")),
            ("Tolerance", Stored::Reals(&[0.1, 0.1])),
        ],
    );
    stream.quantity(
        ("Real", "Real"),
        3.0,
        &[
            ("name", Stored::Text("Factor")),
            ("Tolerance", Stored::Reals(&[-1.0, 1.0])),
        ],
    );
    stream.string("Grade", "B", &[("Tolerance", Stored::Reals(&[-1.0, 1.0]))]);
    stream.quantity(
        ("VOLTAGE", "Supply"),
        24.0,
        &[("Tolerance", Stored::Reals(&[-0.5, 0.5]))],
    );
    let decoded = decode(stream);

    let radius = parameter(&decoded, "Radius");
    assert_eq!(
        radius.tolerance,
        Some(Tolerance::Deviations(Deviations {
            lower: FiniteReal::new(-0.05).unwrap(),
            upper: FiniteReal::new(0.05).unwrap(),
        }))
    );
    let swing = parameter(&decoded, "Swing");
    let Some(Tolerance::Deviations(dev)) = &swing.tolerance else {
        panic!("expected angle deviations: {:?}", swing.tolerance);
    };
    assert!((dev.lower.get() - (-1.0_f64).to_radians()).abs() < 1e-12);
    assert!((dev.upper.get() - 2.0_f64.to_radians()).abs() < 1e-12);

    assert_eq!(parameter(&decoded, "Zero").tolerance, None);
    assert_eq!(parameter(&decoded, "Reversed").tolerance, None);
    assert_eq!(parameter(&decoded, "Equal").tolerance, None);
    assert_eq!(
        parameter(&decoded, "Factor").tolerance,
        Some(Tolerance::Deviations(Deviations {
            lower: FiniteReal::new(-1.0).unwrap(),
            upper: FiniteReal::new(1.0).unwrap(),
        }))
    );
    assert_eq!(parameter(&decoded, "Grade").tolerance, None);
    assert_eq!(parameter(&decoded, "Supply").tolerance, None);

    let tol_key =
        CodecName::new(&cadmpeg_ir::codec_id!("catia"), "tolerance").expect("tolerance option");
    assert!(parameter(&decoded, "Reversed")
        .native_options
        .contains_key(&tol_key));
    assert!(parameter(&decoded, "Equal")
        .native_options
        .contains_key(&tol_key));
    assert!(parameter(&decoded, "Grade")
        .native_options
        .contains_key(&tol_key));
    assert!(parameter(&decoded, "Supply")
        .native_options
        .contains_key(&tol_key));
    let loss = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == CatiaLossCode::HistoryParameterToleranceNative.kind())
        .expect("expected history.parameter-tolerance-native");
    assert_eq!(loss.count, Some(4));
    assert!(loss.message.contains("DI-18"));
    assert!(!charges(
        &decoded,
        CatiaLossCode::HistoryParameterDomainsNative
    ));
}

#[test]
fn a_parameter_set_member_without_a_named_value_is_charged() {
    let mut stream = FormulaStream::new();
    stream.record(
        ("ParameterSet", "ParameterSet"),
        &[("Components", Field::List(&[2]))],
        &[],
    );
    stream.unread_string("Note");
    let decoded = decode(stream);
    assert!(decoded.ir().design.parameters.is_empty());
    let loss = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == CatiaLossCode::HistoryParameterValueUnread.kind())
        .expect("expected history.parameter-value-unread");
    assert_eq!(loss.count, Some(1));
}
