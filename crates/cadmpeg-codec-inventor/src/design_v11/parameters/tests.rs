// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::{PmDcUnitDimension, ReadParameter};
use crate::test_support::{formula, root_part_ir};
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::expr::{print, ExpressionToken, NeutralWire};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::units::Unit;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_test_support::ids::mint;

fn parameter(name: &str, neutral: &str, number: Option<f64>) -> ReadParameter {
    ReadParameter {
        id: ParameterId::mint(format!("inventor:design:parameter#{name}")).expect("id"),
        owner: None,
        name: name.into(),
        formula: formula(neutral, &[]),
        dimension: PmDcUnitDimension::Length,
        number: number.and_then(FiniteReal::new),
        symbol: None,
        native_ref: format!("inventor:record:parameter#{name}"),
    }
}

fn project_parameters(parameters: &[ReadParameter]) -> CadIr {
    project_counts(parameters, &BTreeSet::new())
}

fn project_counts(parameters: &[ReadParameter], counts: &BTreeSet<&ParameterId>) -> CadIr {
    let mut ir = root_part_ir();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    project(
        &ctx,
        &mut ir,
        parameters,
        super::super::ParameterRecords::default(),
        counts,
        &mut Vec::new(),
    )
    .expect("projection");
    ir
}

fn text(parameter: &DesignParameter) -> NeutralWire<ParameterRef> {
    let ParameterDefinition::Expression(Expression::Neutral(Neutral(tree))) = &parameter.definition
    else {
        panic!("neutral expression");
    };
    print(tree).expect("canonical expression")
}

#[test]
fn numeric_expression_keeps_authored_unit_and_canonical_cache() {
    let ir = project_parameters(&[parameter("width", "0.5[in] + 2[mm]", Some(14.7))]);
    let p = &ir.design.parameters[0];
    assert_eq!(text(p).text, "0.5[in] + 2[mm]");
    assert_eq!(p.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(
        p.value,
        Some(ParameterValue::Number(
            FiniteReal::new(14.7).expect("cache")
        ))
    );
    assert_eq!(p.scope.as_str(), "inventor:document:product#root");
    assert_eq!(p.owner, None);
    assert_eq!(p.unit, None);
    assert_eq!(p.tolerance, None);
}

#[test]
fn parameter_reference_and_feature_owner_keep_identity() {
    let width = parameter("width", "10[mm]", Some(10.0));
    let mut half = parameter("half", "", Some(5.0));
    half.formula = formula("$0 / 2", &[&width.id]);
    half.owner = Some(mint::<cadmpeg_ir::design::ids::FeatureId>(
        "inventor:design:feature#sketch",
    ));
    let ir = project_parameters(&[width.clone(), half.clone()]);
    let p = &ir.design.parameters[0];
    assert_eq!(p.id, half.id);
    assert_eq!(p.owner, half.owner.map(ParameterOwner::Feature));
    assert_eq!(text(p).text, "$0 / 2");
    assert_eq!(
        text(p).refs,
        vec![ParameterRef {
            target: RefTarget::Parameter(width.id),
            through: None
        }]
    );
}

#[test]
fn source_expression_retains_text_references_and_cache() {
    let width = parameter("width", "10[mm]", Some(10.0));
    let mut p = parameter("custom", "", Some(4.0));
    p.formula.text = "isolate(width; mm; ul)".into();
    p.formula.references = vec![(8..13, width.id.clone())];
    let ir = project_parameters(&[width.clone(), p]);
    assert_eq!(
        ir.design.parameters[0].definition,
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Inventor,
            tokens: vec![
                ExpressionToken::Text("isolate(".into()),
                ExpressionToken::Reference(ParameterRef {
                    target: RefTarget::Parameter(width.id),
                    through: None
                }),
                ExpressionToken::Text("; mm; ul)".into())
            ],
            unplaced: Vec::new(),
        })
    );
    assert_eq!(
        ir.design.parameters[0].value,
        Some(ParameterValue::Number(FiniteReal::new(4.0).expect("cache")))
    );
}

#[test]
fn a_formula_past_the_depth_of_an_expression_keeps_its_source_text() {
    use cadmpeg_ir::design::expr::{Node, UnaryOp};

    let width = parameter("width", "10[mm]", Some(10.0));
    let mut deep = parameter("deep", "", Some(-10.0));
    deep.formula = formula(
        &format!("{}$0", "-".repeat(MAX_EXPRESSION_DEPTH - 1)),
        &[&width.id],
    );
    let definition = |deep: &ReadParameter| {
        let ir = project_parameters(&[width.clone(), deep.clone()]);
        ir.design.parameters[0].definition.clone()
    };
    assert!(matches!(
        definition(&deep),
        ParameterDefinition::Expression(Expression::Neutral(_))
    ));
    let dashes = format!("-{}", "-".repeat(MAX_EXPRESSION_DEPTH - 1));
    deep.formula.tree = deep.formula.tree.map(|tree| Node::Unary {
        op: UnaryOp::Negate,
        operand: Box::new(tree),
    });
    deep.formula.text.insert(0, '-');
    for (range, _) in &mut deep.formula.references {
        *range = range.start + 1..range.end + 1;
    }
    assert_eq!(
        definition(&deep),
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Inventor,
            tokens: vec![
                ExpressionToken::Text(dashes),
                ExpressionToken::Reference(ParameterRef {
                    target: RefTarget::Parameter(width.id.clone()),
                    through: None
                }),
            ],
            unplaced: Vec::new(),
        })
    );
}

#[test]
fn parameters_of_a_cycle_and_their_readers_keep_their_expressions() {
    let id =
        |name: &str| ParameterId::mint(format!("inventor:design:parameter#{name}")).expect("id");
    let read = |name: &str, neutral: &str, dependency: &str| {
        let mut read = parameter(name, "", Some(2.0));
        read.formula = formula(neutral, &[&id(dependency)]);
        read
    };
    let ir = project_parameters(&[
        read("a", "$0", "b"),
        read("b", "$0", "a"),
        read("c", "$0 + 1[mm]", "a"),
    ]);
    let [a, b, c] = ir.design.parameters.as_slice() else {
        panic!("three parameters");
    };
    for (parameter, stated, target) in [(a, "$0", "b"), (b, "$0", "a"), (c, "$0 + 1[mm]", "a")] {
        let wire = text(parameter);
        assert_eq!(wire.text, stated);
        assert_eq!(wire.refs[0].target, RefTarget::Parameter(id(target)));
    }
}

#[test]
fn ordering_and_ids_are_deterministic() {
    let a = parameter("a", "1[mm]", Some(1.0));
    let z = parameter("z", "2[mm]", Some(2.0));
    let forward = project_parameters(&[a.clone(), z.clone()]);
    let reverse = project_parameters(&[z, a]);
    assert_eq!(forward.design.parameters, reverse.design.parameters);
    assert!(forward.design.parameters[0].id < forward.design.parameters[1].id);
}

#[test]
fn unit_symbols_and_absent_cache_remain_explicit() {
    for symbol in ["mm", "cm", "in", "rad", "deg"] {
        assert!(neutral_unit(symbol).is_some());
    }
    assert_eq!(neutral_unit("ul"), Some(Unit::default()));
    assert_eq!(neutral_unit("unknown"), None);
    let ir = project_parameters(&[parameter("unset", "unknown()", None)]);
    assert_eq!(ir.design.parameters[0].value, None);
    assert!(matches!(
        ir.design.parameters[0].definition,
        ParameterDefinition::Expression(Expression::Source { .. })
    ));
}

#[test]
fn trig_with_dimensionless_argument_stays_source() {
    let ir = project_parameters(&[parameter("ratio", "sin(30)", Some(0.5))]);
    assert!(matches!(
        ir.design.parameters[0].definition,
        ParameterDefinition::Expression(Expression::Source { .. })
    ));
}

#[test]
fn a_tree_of_another_kind_stays_source() {
    for expression in ["sign(0)", "1[mm] + 2[rad]"] {
        let ir = project_parameters(&[parameter("p", expression, Some(1.0))]);
        assert!(matches!(
            ir.design.parameters[0].definition,
            ParameterDefinition::Expression(Expression::Source {
                dialect: ExpressionDialect::Inventor,
                ..
            })
        ));
    }
}

#[test]
fn declared_unit_joins_native_parameter_and_unit_records() {
    let mut read = parameter("length", "1[in]", Some(25.4));
    read.symbol = Some("in".into());
    let mut ir = root_part_ir();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    project(
        &ctx,
        &mut ir,
        &[read],
        super::super::ParameterRecords::default(),
        &BTreeSet::new(),
        &mut Vec::new(),
    )
    .expect("projection");
    assert_eq!(ir.design.parameters[0].unit, neutral_unit("in"));
    assert_eq!(
        ir.design.parameters[0].kind,
        Some(ValueKind::Quantity(Quantity::LENGTH))
    );
    assert_eq!(
        ir.design.parameters[0].value,
        Some(ParameterValue::Number(
            FiniteReal::new(25.4).expect("cache")
        ))
    );
    assert_eq!(text(&ir.design.parameters[0]).text, "1[in]");
}

#[test]
fn quantity_powers_keep_integral_exponents() {
    for (expression, cached) in [("3[mm]^2 / 1[mm]", 9.0), ("(3[mm]^2)^0.5", 3.0)] {
        let ir = project_parameters(&[parameter("length", expression, Some(cached))]);
        assert_eq!(text(&ir.design.parameters[0]).text, expression);
    }
    let ir = project_parameters(&[parameter("length", "3[mm]^0.5", Some(3.0))]);
    assert!(matches!(
        ir.design.parameters[0].definition,
        ParameterDefinition::Expression(Expression::Source { .. })
    ));
}

/// A parameter takes its place in the member list of the one parameter
/// table that names it, and the parameters of an owner that two tables name
/// state no position.
#[test]
fn a_parameter_is_placed_by_its_table_member_list() {
    use crate::design::scope::PmDcParameterTablePayload;
    use crate::pmdc::PmDcReference;
    use crate::record_identity::{Located, RecordTypeId};
    use crate::test_support::sheet_metal::list;

    let length = || crate::design::ParameterValue::Length(Length::new(1.0).expect("length"));
    let (first, first_read) = crate::feature::fillet::tests::parameter(4, length());
    let (second, second_read) = crate::feature::fillet::tests::parameter(5, length());
    let table = |ordinal, members: &[u32]| {
        let payload: PmDcParameterTablePayload = json::from_value(cadmpeg_core::json!({
            "save_version_major": 29, "header_value": 0, "header_id": 0,
            "next": PmDcReference::from_packed(0), "flags": 0,
            "context": PmDcReference::from_packed(0), "members": list(members),
            "names_metadata": null, "names": [], "suffix_len": 0
        }))
        .expect("table payload");
        Located::new(
            payload,
            RecordTypeId::from_bytes(crate::pmdc::inventor_id(1)),
            first.identity.segment_token.clone(),
            ordinal,
        )
    };
    let positions = |tables: &[_]| {
        let mut ir = root_part_ir();
        let admitted = [first_read.clone(), second_read.clone()];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        project(
            &ctx,
            &mut ir,
            &admitted,
            super::super::ParameterRecords {
                parameters: &[first.clone(), second.clone()],
                tables,
            },
            &BTreeSet::new(),
            &mut Vec::new(),
        )
        .expect("projection");
        let by_id = ir
            .design
            .parameters
            .iter()
            .map(|parameter| (parameter.id.clone(), parameter.position))
            .collect::<BTreeMap<_, _>>();
        (by_id[&first_read.id], by_id[&second_read.id])
    };
    assert_eq!(positions(&[table(9, &[6, 5])]), (Some(1), Some(0)));
    assert_eq!(positions(&[table(9, &[6]), table(10, &[5])]), (None, None));
}

#[test]
fn non_part_read_parameters_without_design_records_are_reported() {
    let reads = [
        parameter("first", "1", Some(1.0)),
        parameter("second", "2", Some(2.0)),
    ];
    let input = crate::design_v11::Reads {
        parameters: &reads,
        ..crate::design_v11::Reads::EMPTY
    };
    let mut losses = Vec::new();
    crate::design_v11::omissions::charge_unprojected(&root_part_ir(), input, &mut losses);
    assert_eq!(losses.len(), 2);
    let code = crate::loss::InventorLossCode::DesignRecordsNotStated
        .note("")
        .code;
    assert!(losses.iter().all(|loss| loss.code == code));
    losses.clear();
    crate::design_v11::omissions::charge_unprojected(
        &project_parameters(&reads),
        input,
        &mut losses,
    );
    assert!(losses.is_empty());
}

/// A parameter that drives an instance count is an integer. A parameter that
/// reads it keeps its neutral expression.
#[test]
fn a_count_parameter_is_an_integer() {
    let mut count = parameter("count", "4", Some(4.0));
    count.dimension = PmDcUnitDimension::Dimensionless;
    count.symbol = Some("ul".into());
    let mut span = parameter("span", "", Some(20.0));
    span.formula = formula("$0 * 5[mm]", &[&count.id]);
    let reads = [count.clone(), span];
    let ir = project_counts(&reads, &BTreeSet::from([&count.id]));
    let [stated, span] = ir.design.parameters.as_slice() else {
        panic!("two parameters");
    };
    assert_eq!(stated.kind, Some(ValueKind::Integer));
    assert_eq!(stated.value, Some(ParameterValue::Integer(4)));
    assert_eq!(stated.unit, None);
    assert_eq!(text(stated).text, "4");
    assert_eq!(span.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(text(span).text, "$0 * 5[mm]");

    let ir = project_parameters(&reads);
    assert_eq!(
        ir.design.parameters[0].kind,
        Some(ValueKind::Quantity(Quantity::REAL))
    );
}

#[test]
fn a_length_or_a_fraction_is_no_count() {
    for (dimension, value) in [
        (PmDcUnitDimension::Length, 4.0),
        (PmDcUnitDimension::Dimensionless, 4.5),
    ] {
        let mut read = parameter("count", "4", Some(value));
        read.dimension = dimension;
        let ir = project_counts(std::slice::from_ref(&read), &BTreeSet::from([&read.id]));
        assert_eq!(ir.design.parameters[0].kind, Some(kind_of(dimension)));
    }
}
