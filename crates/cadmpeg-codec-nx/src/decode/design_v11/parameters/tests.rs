// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::ids::mint;

use super::*;

const TABLE: &str = "nx:om-entry-0:feature#equations-0";

fn unit_value(unit: &str) -> serde_json::Value {
    match unit {
        "millimeter" | "inch" | "degree" => json!(unit),
        other => json!({"native": other}),
    }
}

fn expression_record(
    key: &str,
    name: &str,
    unit: &str,
    expression: &str,
    table: &str,
    offset: u64,
    owner: Option<&str>,
) -> serde_json::Value {
    let parsed = crate::om::parameter_name::ParameterName::new(name.to_owned());
    json!({
        "id": format!("nx:om-entry-0:expression#{key}"),
        "object_id": owner.map(|_| 1),
        "record": owner,
        "name": name,
        "parameter_index": parsed.index(),
        "qualifier": parsed.qualifier(),
        "unit": unit_value(unit),
        "expression": expression,
        "source_entry": "om",
        "source_table": table,
        "source_offset": offset,
    })
}

fn parameter(key: &str, name: &str, unit: &str, expression: &str) -> serde_json::Value {
    expression_record(key, name, unit, expression, TABLE, 0, None)
}

fn projected(records: &[serde_json::Value]) -> Vec<DesignParameter> {
    read(records).stated
}

#[test]
fn expression_keeps_its_table_marker() {
    let parameters = projected(&[parameter("1", "p1", "millimeter", "2")]);
    assert_eq!(
        parameters[0]
            .native_options
            .get("nx:expression-table-marker"),
        Some(&NativeOption::Text(Dimension::Literal(
            cadmpeg_core::nonblank_literal!("hostglobalvariables")
        )))
    );
}

fn read(records: &[serde_json::Value]) -> Parameters {
    let mut ir = CadIr::empty();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("nx"))
        .set_arena(&ctx, "expressions", records)
        .unwrap();
    let definition = mint::<ProductDefinitionId>("nx:document:product-definition#root");
    let mut losses = Vec::new();
    let parameters = state(
        cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
        &ir,
        &[],
        &definition,
        &mut losses,
    )
    .unwrap();
    assert!(losses.is_empty());
    parameters
}

fn positions(parameters: &[DesignParameter]) -> Vec<(&str, Option<u32>)> {
    parameters
        .iter()
        .map(|parameter| {
            (
                parameter.name.as_ref().unwrap().as_str(),
                parameter.position,
            )
        })
        .collect()
}

/// An expression's position is its place in the record order of its table,
/// whatever its dependency rank, and expressions of two tables have none.
#[test]
fn an_expression_is_placed_by_the_record_order_of_its_table() {
    let definition = mint::<ProductDefinitionId>("nx:document:product-definition#root");
    let install = |rows: &[(&str, &str, &str, u64)]| {
        let records = rows
            .iter()
            .map(|(key, text, table, offset)| {
                expression_record(key, key, "millimeter", text, table, *offset, None)
            })
            .collect::<Vec<_>>();
        let mut ir = CadIr::empty();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("nx"))
            .set_arena(&ctx, "expressions", &records)
            .unwrap();
        state(
            cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
            &ir,
            &[],
            &definition,
            &mut Vec::new(),
        )
        .unwrap()
        .stated
    };
    let parameters = install(&[("a", "b + 1", TABLE, 10), ("b", "2", TABLE, 20)]);
    assert_eq!(positions(&parameters), [("a", Some(0)), ("b", Some(1))]);
    let other = "nx:om-entry-0:feature#equations-1";
    let parameters = install(&[("a", "b + 1", TABLE, 10), ("b", "2", other, 20)]);
    assert_eq!(positions(&parameters), [("a", None), ("b", None)]);
}

fn definition_json(parameter: &DesignParameter) -> serde_json::Value {
    json::to_value(&parameter.definition).expect("definition")
}

fn reference_json(key: &str) -> serde_json::Value {
    json!({"target": {"kind": "parameter", "value": format!("nx:om-entry-0:parameter#{key}")}})
}

fn neutral(text: &str, refs: &[&str]) -> serde_json::Value {
    json!({"kind": "expression", "value": {"kind": "neutral", "value": {
        "text": text,
        "refs": refs.iter().map(|key| reference_json(key)).collect::<Vec<_>>(),
        "measures": [],
    }}})
}

fn source(tokens: &serde_json::Value) -> serde_json::Value {
    json!({"kind": "expression", "value": {"kind": "source", "value": {
        "dialect": {"kind": "nx"}, "tokens": tokens, "unplaced": [],
    }}})
}

#[test]
fn a_literal_is_in_the_declared_unit_and_states_its_value() {
    let projected = projected(&[
        parameter("1", "p1", "millimeter", "10"),
        parameter("2", "p2", "degree", "-30"),
        parameter("3", "p3", "inch", " 2.5 "),
    ]);

    assert_eq!(projected[0].owner, None);
    assert_eq!(
        projected[0].name.as_ref().map(NonBlankString::as_str),
        Some("p1")
    );
    assert_eq!(
        projected[0].kind,
        Some(ValueKind::Quantity(Quantity::LENGTH))
    );
    assert_eq!(projected[0].unit, Some(UnitSymbol::Mm.into()));
    assert_eq!(definition_json(&projected[0]), neutral("10[mm]", &[]));
    assert_eq!(definition_json(&projected[1]), neutral("-30[deg]", &[]));
    assert_eq!(definition_json(&projected[2]), neutral("2.5[in]", &[]));
    assert_eq!(
        projected[0].value,
        Some(ParameterValue::Number(FiniteReal::new(10.0).unwrap()))
    );
    assert_eq!(
        projected[1].kind,
        Some(ValueKind::Quantity(Quantity::ANGLE))
    );
    assert_eq!(
        projected[1].value,
        Some(ParameterValue::Number(
            FiniteReal::new((-30.0f64).to_radians()).unwrap()
        ))
    );
    assert_eq!(
        projected[2].value,
        Some(ParameterValue::Number(FiniteReal::new(63.5).unwrap()))
    );
    assert_eq!(
        projected[0]
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("nx:om-entry-0:expression#1")
    );
}

#[test]
fn a_unit_of_unit_symbols_declares_its_quantity() {
    let projected = projected(&[
        parameter("1", "p1", "kg", "2"),
        parameter("2", "p2", "mm^3", "8"),
        parameter("3", "p3", "N/mm^2(MPa)", "3"),
        parameter("4", "p4", "1/mm", "4"),
        parameter("5", "p5", "C", "20"),
    ]);
    let kinds = projected
        .iter()
        .map(|parameter| json::to_value(&parameter.kind).unwrap())
        .collect::<Vec<_>>();
    let quantity = |length: i8, mass: i8, time: i8| json!({"kind": "quantity", "value": {"length": length, "mass": mass, "angle": 0, "time": time}});
    assert_eq!(
        kinds,
        [
            quantity(0, 1, 0),
            quantity(3, 0, 0),
            quantity(-1, 1, -2),
            quantity(-1, 0, 0),
            json!({"kind": "native", "value": "nx:C"}),
        ]
    );
    assert_eq!(
        json::to_value(&projected[2].unit).unwrap(),
        json!([
            {"symbol": "kg", "power": 1},
            {"symbol": "m", "power": 1},
            {"symbol": "s", "power": -2},
            {"symbol": "mm", "power": -2},
        ])
    );
    assert_eq!(
        projected[2].value,
        Some(ParameterValue::Number(FiniteReal::new(3000.0).unwrap()))
    );
    assert_eq!(projected[4].unit, None);
    assert_eq!(projected[4].value, None);
}

#[test]
fn a_formula_over_references_is_a_neutral_tree() {
    let projected = projected(&[
        parameter("1", "p1", "millimeter", "10"),
        parameter("2", "p2", "millimeter", "p1 + p3"),
        parameter("3", "p3", "inch", "1"),
        parameter("4", "p4", "millimeter", "p1*2 + p3 / .5"),
    ]);
    assert_eq!(
        definition_json(&projected[1]),
        neutral("$0 + $1", &["1", "3"])
    );
    assert_eq!(projected[1].value, None);
    assert!(matches!(
        projected[3].definition,
        ParameterDefinition::Expression(Expression::Source { .. })
    ));
}

#[test]
fn nx_trigonometry_reads_degrees() {
    let projected = projected(&[
        parameter("1", "p1", "millimeter", "10"),
        parameter("2", "p2", "millimeter", "sin(p1 / p5) * p1 * deg(p1 / p5)"),
        parameter("3", "p3", "degree", "45"),
        parameter("4", "p4", "millimeter", "cos(p3) * p1 + pi() * p1"),
        parameter("5", "p5", "millimeter", "4"),
    ]);
    assert_eq!(
        definition_json(&projected[1]),
        neutral(
            "sin($0 / $1 * 1[deg]) * $0 * ($0 / $1 * 1[rad] / 1[deg])",
            &["1", "5"]
        )
    );
    assert_eq!(
        definition_json(&projected[3]),
        neutral("cos($0) * $1 + pi * $1", &["3", "1"])
    );
}

#[test]
fn a_formula_with_a_literal_among_its_terms_keeps_the_source_text() {
    let projected = projected(&[
        parameter("1", "p1", "millimeter", "10"),
        parameter("2", "p2", "millimeter", "p1 + 5"),
        parameter("3", "p3", "millimeter", "max(p1, 2)"),
    ]);
    assert_eq!(
        definition_json(&projected[1]),
        source(&json!([
            {"kind": "reference", "value": reference_json("1")},
            {"kind": "text", "value": " + 5"},
        ]))
    );
    assert_eq!(
        definition_json(&projected[2]),
        source(&json!([
            {"kind": "text", "value": "max("},
            {"kind": "reference", "value": reference_json("1")},
            {"kind": "text", "value": ", 2)"},
        ]))
    );
}

#[test]
fn an_untranslated_construct_keeps_the_source_text() {
    let projected = projected(&[
        parameter("1", "p1", "millimeter", "10"),
        parameter("2", "p2", "millimeter", "tan(p1) * q"),
        parameter("3", "p3", "C", "p1 * p1"),
        parameter("4", "p4", "degree", "p1"),
        parameter("5", "p5", "mm^2", "p1 * p1"),
    ]);
    assert_eq!(
        definition_json(&projected[1]),
        source(&json!([
            {"kind": "text", "value": "tan("},
            {"kind": "reference", "value": reference_json("1")},
            {"kind": "text", "value": ") * q"},
        ]))
    );
    assert_eq!(
        projected[2].kind,
        Some(ValueKind::Native(
            NonBlankString::new("nx:C".to_owned()).unwrap()
        ))
    );
    assert_eq!(projected[2].unit, None);
    assert!(matches!(
        projected[2].definition,
        ParameterDefinition::Expression(Expression::Source { .. })
    ));
    // A source expression holds text, so its one reference is unplaced.
    assert_eq!(
        definition_json(&projected[3]),
        json!({"kind": "expression", "value": {"kind": "source", "value": {
            "dialect": {"kind": "nx"},
            "tokens": [{"kind": "text", "value": "p1"}],
            "unplaced": [reference_json("1")],
        }}})
    );
    assert_eq!(definition_json(&projected[4]), neutral("$0 * $0", &["1"]));
}

#[test]
fn a_name_repeated_in_one_table_resolves_no_reference() {
    let projected = projected(&[
        parameter("1", "p1", "millimeter", "10"),
        parameter("2", "p1", "millimeter", "20"),
        parameter("3", "p3", "millimeter", "p1"),
    ]);
    assert_eq!(
        definition_json(&projected[2]),
        source(&json!([{"kind": "text", "value": "p1"}]))
    );
}

/// A name repeated in one table is the expression of the formula's own unit.
#[test]
fn a_name_repeated_in_one_table_resolves_within_the_declared_unit() {
    let read = read(&[
        parameter("angle", "p1", "degree", "30"),
        parameter("length", "p1", "millimeter", "5"),
        parameter("formula", "p2", "millimeter", "p1"),
    ]);
    let formula = read
        .stated
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "p2")
        })
        .unwrap();
    assert_eq!(definition_json(formula), neutral("$0", &["length"]));
    assert_eq!(read.unread, Vec::<ParameterId>::new());
}

#[test]
fn an_unread_unit_or_name_is_unread() {
    let read = read(&[
        parameter("a", "p1", "millimeter", "5"),
        parameter("b", "p2", "millimeter", "p1 + 1"),
        parameter("c", "p3", "custom/unit", "4"),
        parameter("d", "p4", "millimeter", "p9 + 1"),
        parameter("e", "p5", "millimeter", "1"),
        parameter("f", "p5", "millimeter", "2"),
        parameter("g", "p6", "millimeter", "p5"),
        parameter("h", "p7", "millimeter", "width + 1"),
        parameter("i", "p8", "millimeter", "sin ( p1 ) + pi()"),
        parameter("j", "p10", "millimeter", "p1 ? 1"),
    ]);
    let keys = read
        .unread
        .iter()
        .map(ParameterId::as_str)
        .collect::<Vec<_>>();
    assert_eq!(
        keys,
        [
            "nx:om-entry-0:parameter#c",
            "nx:om-entry-0:parameter#d",
            "nx:om-entry-0:parameter#g",
            "nx:om-entry-0:parameter#h",
            "nx:om-entry-0:parameter#j",
        ]
    );
}

#[test]
fn a_declaration_cache_is_used_in_the_declared_unit() {
    let mut ir = CadIr::empty();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("nx"));
    let mut expression = parameter("1", "p1", "inch", "1 / 2");
    expression["declaration"] = json!("nx:om:declaration#1");
    namespace
        .set_arena(&ctx, "expressions", &[expression])
        .unwrap();
    namespace
        .set_arena(
            &ctx,
            "expression_declarations",
            &[json!({
                "id": "nx:om:declaration#1", "object_id": 1, "record": "record",
                "name": "p1", "parameter_index": 1, "cached_value": 0.5,
                "source_entry": "om", "source_offset": 0
            })],
        )
        .unwrap();
    let scope = mint::<ProductDefinitionId>("nx:document:product-definition#root");
    let parameters = state(
        cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
        &ir,
        &[],
        &scope,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(
        parameters.stated[0].value,
        Some(ParameterValue::Number(FiniteReal::new(12.7).unwrap()))
    );
    let mut first = parameter("1", "p1", "inch", "1 / 2");
    let mut second = parameter("2", "p2", "inch", "1 / 2");
    first["declaration"] = json!("nx:om:declaration#1");
    second["declaration"] = json!("nx:om:declaration#1");
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("nx"))
        .set_arena(&ctx, "expressions", &[first, second])
        .unwrap();
    let parameters = state(
        cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
        &ir,
        &[],
        &scope,
        &mut Vec::new(),
    )
    .unwrap();
    assert!(parameters
        .stated
        .iter()
        .all(|parameter| parameter.value.is_none()));
}

#[test]
fn an_unindexed_cache_is_used_without_a_declaration() {
    let mut expression = parameter("1", "p1", "millimeter", "11 / 2");
    expression["cached_value"] = json!(5.5);
    let parameters = projected(&[expression]);
    assert_eq!(
        parameters[0].value,
        Some(ParameterValue::Number(FiniteReal::new(5.5).unwrap()))
    );
}
