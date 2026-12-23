use super::super::ExpressionUnit;
use super::{assert_evaluated, parameter_formula};

#[test]
fn graph_scopes_equal_names_by_native_unit_label() {
    let expression =
        |id, name, unit, formula, value| parameter_formula(id, "table", name, unit, formula, value);
    let expressions = vec![
        expression(
            "custom-p1",
            "p1",
            ExpressionUnit::Native("custom/unit".into()),
            "3",
            Some(3.0),
        ),
        expression(
            "custom-p2",
            "p2",
            ExpressionUnit::Native("custom/unit".into()),
            "p1 * 4",
            None,
        ),
        expression(
            "other-p1",
            "p1",
            ExpressionUnit::Native("other/unit".into()),
            "9",
            Some(9.0),
        ),
        expression(
            "other-p2",
            "p2",
            ExpressionUnit::Native("other/unit".into()),
            "p1 * 4",
            None,
        ),
        expression(
            "millimeter-p1",
            "p1",
            ExpressionUnit::Millimeter,
            "5",
            Some(5.0),
        ),
        expression(
            "millimeter-p2",
            "p2",
            ExpressionUnit::Millimeter,
            "p1 * 2",
            None,
        ),
    ];

    assert_evaluated(
        expressions,
        &[(1, Some(12.0)), (3, Some(36.0)), (5, Some(10.0))],
    );
}
