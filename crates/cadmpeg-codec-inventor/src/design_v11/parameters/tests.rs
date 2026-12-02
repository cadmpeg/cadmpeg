// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::{PmDcUnitDimension, ReadParameter};
use crate::test_support::root_part_ir;
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::scalar::{FiniteReal, Length};

fn parameter(name: &str, text: &str, number: Option<f64>) -> ReadParameter {
    ReadParameter {
        id: ParameterId::mint(format!("inventor:design:parameter#{name}")).expect("id"),
        owner: None,
        source_ordinal: 0,
        closure_ordinal: 0,
        name: name.into(),
        expression: text.into(),
        dependencies: Vec::new(),
        dimension: PmDcUnitDimension::Length,
        number: number.and_then(FiniteReal::new),
        symbol: None,
        native_ref: format!("inventor:record:parameter#{name}"),
    }
}

fn project_parameters(parameters: &[ReadParameter]) -> CadIr {
    let mut ir = root_part_ir();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    project(
        &ctx,
        &mut ir,
        parameters,
        super::super::ParameterRecords::default(),
    )
    .expect("projection");
    ir
}

fn text(parameter: &DesignParameter) -> expr::NeutralWire<ParameterRef> {
    let ParameterDefinition::Expression(Expression::Neutral(Neutral(tree))) = &parameter.definition
    else {
        panic!("neutral expression");
    };
    expr::print(tree).expect("canonical expression")
}

#[test]
fn numeric_expression_keeps_authored_unit_and_canonical_cache() {
    let ir = project_parameters(&[parameter("width", "(0.5 in) + (2 mm)", Some(14.7))]);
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
    let width = parameter("width", "10 mm", Some(10.0));
    let mut half = parameter("half", "width / (2 ul)", Some(5.0));
    half.dependencies.extend([width.id.clone()]);
    half.owner = Some(
        cadmpeg_ir::features::FeatureId::mint("inventor:design:feature#sketch").expect("feature"),
    );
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
    let width = parameter("width", "10 mm", Some(10.0));
    let mut p = parameter("custom", "isolate(width; mm; ul)", Some(4.0));
    p.dependencies.extend([width.id.clone()]);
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
fn ordering_and_ids_are_deterministic() {
    let a = parameter("a", "1 mm", Some(1.0));
    let z = parameter("z", "2 mm", Some(2.0));
    let forward = project_parameters(&[a.clone(), z.clone()]);
    let reverse = project_parameters(&[z, a]);
    assert_eq!(forward.design.parameters, reverse.design.parameters);
    assert!(forward.design.parameters[0].id < forward.design.parameters[1].id);
}

#[test]
fn unit_symbols_and_absent_cache_remain_explicit() {
    for symbol in ["mm", "cm", "in", "rad", "deg"] {
        assert!(unit(symbol).is_some());
    }
    assert_eq!(unit("ul"), Some(Unit::default()));
    assert_eq!(unit("unknown"), None);
    let ir = project_parameters(&[parameter("unset", "unknown()", None)]);
    assert_eq!(ir.design.parameters[0].value, None);
    assert!(matches!(
        ir.design.parameters[0].definition,
        ParameterDefinition::Expression(Expression::Source { .. })
    ));
}

#[test]
fn trig_with_dimensionless_argument_stays_source() {
    let ir = project_parameters(&[parameter("ratio", "sin(30 ul)", Some(0.5))]);
    assert!(matches!(
        ir.design.parameters[0].definition,
        ParameterDefinition::Expression(Expression::Source { .. })
    ));
}

#[test]
fn ambiguous_sign_and_modulo_stay_source() {
    for expression in ["sign(0)", "-3 % 2", "1 mm + 2 rad"] {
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
    let mut read = parameter("length", "1 in", Some(25.4));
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
    )
    .expect("projection");
    assert_eq!(ir.design.parameters[0].unit, unit("in"));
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
    for (expression, expected, cached) in [
        ("(3 mm)^2 / (1 mm)", "3[mm]^2 / 1[mm]", 9.0),
        ("((3 mm)^2)^0.5", "(3[mm]^2)^0.5", 3.0),
    ] {
        let ir = project_parameters(&[parameter("length", expression, Some(cached))]);
        assert_eq!(text(&ir.design.parameters[0]).text, expected);
    }
    let ir = project_parameters(&[parameter("length", "(3 mm)^0.5", Some(3.0))]);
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

    let length = || {
        cadmpeg_ir::features::parameters::ParameterValue::Length(Length::new(1.0).expect("length"))
    };
    let (first, first_legacy) = crate::feature::fillet::tests::parameter(4, length());
    let (second, second_legacy) = crate::feature::fillet::tests::parameter(5, length());
    let read = |raw: &crate::design::PmDcParameter,
                legacy: &cadmpeg_ir::features::parameters::DesignParameter| {
        ReadParameter {
            id: legacy.id.clone(),
            owner: legacy.owner.clone(),
            source_ordinal: legacy.ordinal,
            closure_ordinal: legacy.ordinal,
            name: legacy.name.clone(),
            expression: legacy.expression.clone(),
            dependencies: Vec::new(),
            dimension: PmDcUnitDimension::Length,
            number: Some(FiniteReal::new(1.0).expect("cache")),
            symbol: None,
            native_ref: raw.id(),
        }
    };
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
        let admitted = [read(&first, &first_legacy), read(&second, &second_legacy)];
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
        )
        .expect("projection");
        let by_id = ir
            .design
            .parameters
            .iter()
            .map(|parameter| (parameter.id.clone(), parameter.position))
            .collect::<BTreeMap<_, _>>();
        (by_id[&first_legacy.id], by_id[&second_legacy.id])
    };
    assert_eq!(positions(&[table(9, &[6, 5])]), (Some(1), Some(0)));
    assert_eq!(positions(&[table(9, &[6]), table(10, &[5])]), (None, None));
}

#[test]
fn loss_names_parameter_evaluation_order_only_when_design_positions_do_not_state_it() {
    let mut first = parameter("first", "1", Some(1.0));
    let mut second = parameter("second", "2", Some(2.0));
    first.closure_ordinal = 0;
    second.closure_ordinal = 1;
    let reads = [first, second];
    let mut ir = project_parameters(&reads);
    let mut losses = Vec::new();
    crate::design_v11::omissions::parameter_order(&ir, &reads, &mut losses);
    assert_eq!(losses.len(), 2);
    assert!(losses.iter().all(|loss| loss.code
        == crate::loss::InventorLossCode::ParameterOrderNotStated
            .note("")
            .code));
    for (position, parameter) in ir.design.parameters.iter_mut().enumerate() {
        parameter.position = Some(u32::try_from(position).expect("position"));
    }
    losses.clear();
    crate::design_v11::omissions::parameter_order(&ir, &reads, &mut losses);
    assert!(losses.is_empty());
    ir.design.parameters[0].position = Some(1);
    ir.design.parameters[1].position = Some(0);
    crate::design_v11::omissions::parameter_order(&ir, &reads, &mut losses);
    assert_eq!(losses.len(), 2);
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
