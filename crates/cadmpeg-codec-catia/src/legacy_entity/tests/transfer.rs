// SPDX-License-Identifier: Apache-2.0
//! Legacy-entity dump tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use cadmpeg_test_support::wire;

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::parameter::DesignParameter as Parameter;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::report::decode::CoverageKey;
use cadmpeg_ir::scalar::{FiniteReal, Length};

use crate::coverage;
use crate::native::CatiaNative;
use crate::test_support::test_container::zero_entity_catpart;
use crate::test_support::test_legacy_run::Run;
use crate::test_support::test_parameters::{name, stored, text, Value};
use crate::CatiaCodec;

#[test]
fn decode_accounts_for_unresolved_legacy_entity_runs() {
    let mut bytes = zero_entity_catpart();
    for (entity_id, lead) in [(1_u32, 0x81), (3, 0xe5), (8, 0xfd)] {
        bytes.push(0xea);
        bytes.extend(entity_id.to_le_bytes());
        bytes.extend([lead, 0xfd, 0x8c]);
    }
    bytes.extend(b"\xde\x04\xfe\xfe\x12CATCatalogManager");

    let decoded = crate::test_support::decode_catpart(bytes);
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_LEGACY_ENTITY_RUN_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_LEGACY_ENTITY_IDENTITY_COUNT.as_str()
        ),
        3
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_LEGACY_IDENTITY_LEAD_81_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_LEGACY_IDENTITY_LEAD_82_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_LEGACY_IDENTITY_LEAD_E5_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_LEGACY_IDENTITY_LEAD_FD_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_LEGACY_FIELD_COUNT.as_str()
        ),
        0
    );
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::DesignIntent
            && loss.message.contains("legacy design run")
    }));
}

fn decode(run: &Run) -> DecodeResult {
    let mut bytes = zero_entity_catpart();
    bytes.extend(run.closed());
    CatiaCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode a legacy run")
}

fn count(decoded: &DecodeResult, key: CoverageKey) -> usize {
    wire::coverage_count(decoded.report(), key.as_str())
}

fn native(decoded: &DecodeResult) -> CatiaNative {
    let namespace = decoded
        .ir()
        .native
        .namespace_any("catia")
        .expect("CATIA native namespace");
    CatiaNative::load(namespace).expect("load the native records")
}

fn parameter<'d>(decoded: &'d DecodeResult, expected: &str) -> &'d Parameter {
    decoded
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| name(parameter) == expected)
        .unwrap_or_else(|| panic!("missing {expected}"))
}

fn real(value: f64) -> Value {
    Value::Real(FiniteReal::new(value).expect("finite"))
}

fn has_loss(decoded: &DecodeResult, code: &str) -> bool {
    let losses = &decoded.report().losses;
    losses.iter().any(|loss| loss.code.local_code() == code)
}

#[test]
fn a_relation_pairs_the_body_and_the_param_text_of_a_record() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Relation", 10);
    run.identity(2)
        .text("body", "2 * #1_")
        .text("param", "(#1_ : #In LENGTH) : LENGTH")
        .integer("synchrone", 1)
        .head("Relation", 11);
    run.identity(3)
        .text("body", "#1_ + 1")
        .integer("synchrone", 0);
    let decoded = decode(&run);
    assert_eq!(count(&decoded, coverage::DECODED_LEGACY_FIELD_COUNT), 5);
    assert_eq!(
        count(&decoded, coverage::DECODED_LEGACY_TEXT_FIELD_COUNT),
        3
    );
    assert_eq!(
        count(
            &decoded,
            coverage::DECODED_LEGACY_SYNCHRONOUS_RELATION_COUNT
        ),
        1
    );
    assert_eq!(
        count(
            &decoded,
            coverage::DECODED_LEGACY_ASYNCHRONOUS_RELATION_COUNT
        ),
        1
    );
    let native = native(&decoded);
    let [relation] = native.legacy_entity_runs[0].relations.as_slice() else {
        panic!("one relation");
    };
    assert_eq!(relation.expression, "2 * #1_");
    assert_eq!(relation.inputs[0].parameter, "#1_");
    assert_eq!(relation.result_type, "LENGTH");
}

#[test]
fn an_inline_real_transfers_under_its_role_at_each_occurrence() {
    let mut run = Run::new(&[]);
    run.identity(1)
        .field_real("Hole_Diameter", 9.0)
        .field_real("zoom", 0.5)
        .head("Bag", 10);
    run.identity(2)
        .field_real("Hole_Diameter", 7.0)
        .field_real("Hole_Depth", 1.0)
        .reals("Matrix", &[1.0, 2.5]);
    let decoded = decode(&run);
    let parameters = &decoded.ir().design.parameters;
    assert_eq!(parameters.len(), 4);
    let mut diameters = parameters
        .iter()
        .filter(|parameter| name(parameter).starts_with("Hole_Diameter"))
        .map(|parameter| {
            assert_eq!(parameter.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
            text(parameter)
        })
        .collect::<Vec<_>>();
    diameters.sort_unstable();
    assert_eq!(diameters, ["7[mm]", "9[mm]"]);
    assert_eq!(stored(parameter(&decoded, "zoom")), Some(real(0.5)));
    assert_eq!(stored(parameter(&decoded, "Hole_Depth")), Some(real(1.0)));
    assert!(has_loss(&decoded, "history.legacy-inline-quantity-unread"));
    assert!(!has_loss(&decoded, "history.legacy-names-unresolved"));
    assert!(validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn an_inline_real_with_a_role_outside_the_table_does_not_transfer() {
    let mut run = Run::new(&[]);
    run.identity(1).field_real("Depth", 4.0);
    run.bytes.push(0xf0);
    run.selector(7);
    run.bytes.extend([0xe8, 0xc0, 0x07, 0x01, 0xe7, 0xfe]);
    let decoded = decode(&run);
    let [depth] = decoded.ir().design.parameters.as_slice() else {
        panic!("one parameter");
    };
    assert_eq!(name(depth), "Depth");
    assert!(has_loss(&decoded, "history.legacy-names-unresolved"));
    let field = &native(&decoded).legacy_entity_runs[0].fields[1];
    assert_eq!((field.role.as_ref(), field.role_entry), (None, Some(188)));
}

fn named_values() -> Run {
    let mut run = Run::new(&[]);
    run.identity(1).value_head("LENGTH", 10);
    run.identity(2)
        .text("name", "Width")
        .real_value("LENGTH", 12.5);
    run.value_head("ANGLE", 11);
    run.identity(3)
        .text("name", "Slope")
        .real_value("ANGLE", 90.0);
    run.value_head("Real", 12);
    run.identity(4).text("name", "Margin").plain_real(1.0);
    run.value_head("MASS", 13);
    run.identity(5)
        .text("name", "Weight")
        .real_value("MASS", 2.5);
    run.value_head("Integer", 14);
    run.identity(6).text("name", "Count").plain_integer(80);
    run.value_head("Boolean", 15);
    run.identity(7)
        .text("name", "Closed")
        .integer_value("Boolean", 2);
    run.value_head("String", 16);
    run.identity(8).text("name", "Shape").string(Some("dish"));
    run.value_head("String", 17);
    run.identity(9).text("name", "Unit").string(None);
    run.value_head("Mode", 18);
    run.identity(10)
        .text("name", "Mode")
        .integer_value("Mode", 2);
    run.value_head("LENGTH", 19);
    run.identity(11).real_value("LENGTH", 3.5);
    run
}

#[test]
fn a_named_value_record_is_a_parameter_of_its_type() {
    let decoded = decode(&named_values());
    assert_eq!(
        count(&decoded, coverage::DECODED_LEGACY_TYPED_VALUE_COUNT),
        10
    );
    assert_eq!(
        count(&decoded, coverage::DECODED_LEGACY_NAMED_VALUE_COUNT),
        9
    );
    assert_eq!(
        count(&decoded, coverage::TRANSFERRED_LEGACY_PARAMETER_COUNT),
        9
    );
    let value = |name| stored(parameter(&decoded, name));
    assert_eq!(
        value("Width"),
        Some(Value::Length(Length::new(12.5).expect("length")))
    );
    let Some(Value::Angle(slope)) = value("Slope") else {
        panic!("an angle");
    };
    assert!((slope.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    assert_eq!(value("Margin"), Some(real(1.0)));
    assert_eq!(value("Weight"), Some(real(2.5)));
    assert_eq!(value("Count"), Some(Value::Integer(80)));
    assert_eq!(value("Closed"), Some(Value::Boolean(true)));
    assert_eq!(value("Shape"), Some(Value::String("dish".to_owned())));
    assert_eq!(value("Unit"), None);
    assert_eq!(value("Mode"), Some(Value::Integer(2)));
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.local_code() == "history.legacy-inline-quantity-unread"
            && loss.message.starts_with("2 legacy value(s)")
    }));
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.local_code() == "history.legacy-names-unresolved" && loss.count == Some(1)
    }));
    assert!(validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn a_boolean_record_with_another_number_is_a_boolean_without_a_value() {
    let mut run = Run::new(&[]);
    run.value_head("Real", 12);
    run.identity(1).text("name", "Margin").plain_real(1.0);
    run.value_head("Boolean", 15);
    run.identity(2)
        .text("name", "Closed")
        .integer_value("Boolean", 3);
    let decoded = decode(&run);
    let closed = parameter(&decoded, "Closed");
    assert_eq!(
        (&closed.kind, &closed.value),
        (&Some(ValueKind::Boolean), &None)
    );
    assert!(!has_loss(&decoded, "history.legacy-inline-quantity-unread"));
    assert!(has_loss(&decoded, "history.parameter-value-unread"));
}

#[test]
fn a_non_finite_inline_real_is_charged_as_unread() {
    let mut run = Run::new(&[]);
    run.identity(1).field_real("Depth", f64::NAN);
    let decoded = decode(&run);
    assert!(decoded.ir().design.parameters.is_empty());
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.local_code() == "history.parameter-value-unread" && loss.count == Some(1)
    }));
    assert!(validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}
