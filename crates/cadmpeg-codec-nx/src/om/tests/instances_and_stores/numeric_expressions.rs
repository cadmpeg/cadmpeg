use crate::om::numeric_expressions;
use crate::om::ExpressionUnit;
use crate::test_support::test_om::global_variable_expressions;

fn evaluate_constant_expression_for_test(text: &str) -> Option<cadmpeg_ir::scalar::FiniteReal> {
    crate::formula::constant(text)
}

fn expression_declaration_name_for_test(
    bytes: &[u8],
) -> Option<crate::om::ExpressionDeclarationName<'_>> {
    crate::om::expression_declaration_name(bytes)
}

#[test]
fn om_numeric_expression_types_only_canonical_parameter_names() {
    for name in ["p12foo", "p12_", "p4294967296_radius"] {
        let text = format!("(Number [mm]) {name}: 5; ");
        let bytes = global_variable_expressions(&[text.as_bytes()]);

        let expressions = numeric_expressions(&bytes);
        assert_eq!(expressions.len(), 1);
        assert_eq!(expressions[0].name.as_str(), name);
        assert_eq!(expressions[0].name.index(), None);
        assert_eq!(expressions[0].name.qualifier(), None);
    }
    assert!(expression_declaration_name_for_test(b"\x04\x08p12foo\0").is_none());
    assert!(expression_declaration_name_for_test(b"\x04\x06p12_\0").is_none());
}

#[test]
fn om_numeric_expression_evaluates_constant_arithmetic_formula() {
    let text = b"(Number [mm]) p9: (193.94 - 6) / 2 + 1.5e1; ";
    let bytes = global_variable_expressions(&[text]);

    let expressions = numeric_expressions(&bytes);
    assert_eq!(expressions.len(), 1);
    assert_eq!(expressions[0].expression, "(193.94 - 6) / 2 + 1.5e1");
    assert_eq!(
        expressions[0]
            .constant_value()
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(108.97)
    );
}

#[test]
fn om_numeric_expression_accepts_inches_and_terminal_comments() {
    let texts = [
        b"(Number [in]) p1: 0.5; ".as_slice(),
        b"(Number [in]) p2: p1 * 2; // Used By ...\n".as_slice(),
        b"(Number [custom/unit]) p3: 4; ".as_slice(),
    ];
    let bytes = global_variable_expressions(&texts);

    let expressions = numeric_expressions(&bytes);

    assert_eq!(expressions.len(), 3);
    assert_eq!(expressions[0].unit, ExpressionUnit::Inch);
    assert_eq!(expressions[0].expression, "0.5");
    assert_eq!(
        expressions[0]
            .constant_value()
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(0.5)
    );
    assert_eq!(expressions[1].expression, "p1 * 2");
    assert_eq!(expressions[1].constant_value(), None);
    assert_eq!(
        expressions[2].unit,
        ExpressionUnit::Native("custom/unit".into())
    );
    assert_eq!(
        expressions[2]
            .constant_value()
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(4.0)
    );
}

#[test]
fn om_numeric_expression_applies_power_before_unary_sign() {
    for (formula, expected) in [
        ("-2^2", -4.0),
        ("(-2)^2", 4.0),
        ("2^-2", 0.25),
        ("2^3^2", 512.0),
    ] {
        assert_eq!(
            evaluate_constant_expression_for_test(formula).map(cadmpeg_ir::scalar::FiniteReal::get),
            Some(expected),
            "{formula}"
        );
    }
}

#[test]
fn om_numeric_expression_parser_handles_deep_nesting_without_recursion() {
    const DEPTH: usize = 16 * 1024;

    let nested = format!("{}1{}", "(".repeat(DEPTH), ")".repeat(DEPTH));
    assert_eq!(
        evaluate_constant_expression_for_test(&nested).map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(1.0)
    );

    let unary = format!("{}1", "+".repeat(DEPTH));
    assert_eq!(
        evaluate_constant_expression_for_test(&unary).map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(1.0)
    );

    let malformed = format!("{}1", "(".repeat(DEPTH));
    assert_eq!(evaluate_constant_expression_for_test(&malformed), None);
}

#[test]
fn om_numeric_expression_evaluates_deep_operator_nesting_past_document_depth() {
    const DEPTH: usize = 65;
    let formula = format!("{}1{}", "1-(".repeat(DEPTH), ")".repeat(DEPTH));
    // 1 - (1 - (1 - ... 1)) with 65 nested subtractions evaluates to 0.0.
    assert_eq!(
        evaluate_constant_expression_for_test(&formula).map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(0.0)
    );

    // Deep formula gives the exact same IEEE-754 bits as the flat expression via expr_eval.
    for flat in ["2^0.5", "-2^2", "2^-3^2", "2^3^2", "(-2)^2", "3*4-5/2"] {
        let deep = format!("{}({flat}){}", "0+(".repeat(DEPTH), ")".repeat(DEPTH));
        let deep_bits = evaluate_constant_expression_for_test(&deep).map(|v| v.get().to_bits());
        let flat_bits = evaluate_constant_expression_for_test(flat).map(|v| v.get().to_bits());
        assert_eq!(deep_bits, flat_bits, "mismatch for {flat}");
        assert!(flat_bits.is_some(), "expected value for {flat}");
    }

    // Domain refusals stay refused both flat and deep.
    for invalid in ["1/0", "(-2)^0.5"] {
        assert_eq!(evaluate_constant_expression_for_test(invalid), None);
        let deep = format!("{}({invalid}){}", "0+(".repeat(DEPTH), ")".repeat(DEPTH));
        assert_eq!(evaluate_constant_expression_for_test(&deep), None);
    }
}

#[test]
fn om_numeric_expression_table_is_independent_of_entity_indexing() {
    let bytes = b"hostglobalvariables\x99\x04P(Number [degrees]) p8_CircularPattern_pattern_Circular_Dir_offset_angle: 120; \x00";
    let expressions = numeric_expressions(bytes);
    assert_eq!(expressions.len(), 1);
    assert_eq!(expressions[0].object_id, None);
    assert_eq!(
        expressions[0].name.as_str(),
        "p8_CircularPattern_pattern_Circular_Dir_offset_angle"
    );
    assert_eq!(expressions[0].name.index(), Some(8));
    assert_eq!(
        expressions[0].name.qualifier(),
        Some("CircularPattern_pattern_Circular_Dir_offset_angle")
    );
    assert_eq!(
        expressions[0]
            .constant_value()
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(120.0)
    );
}
