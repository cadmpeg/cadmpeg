// SPDX-License-Identifier: Apache-2.0
//! Parameter, equation, and configuration-local scalar decode tests.

use crate::test_support::design::{feature, parameter};
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::EditableDecodeResult;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::resolved_features_payload_with_names;
use crate::test_support::history::resolved_features_payload_with_names_relation_and_scalar;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

const EPS_VALUE: f64 = 1.0e-12;

#[test]
fn decode_projects_every_dimension_as_a_neutral_parameter() {
    use cadmpeg_ir::design::parameter::ParameterValue;
    let mut source = sldprt_with_body(&triangle_body());
    let keywords = format!(
        r#"<Keywords><Feature Name="Inputs" Type="EquationDriven" id="16">
            <Dimension Name="Angle">90deg</Dimension>
            <Dimension Name="DisplayAngle">45.00{degree}</Dimension>
            <Dimension Name="Count">4</Dimension>
            <Dimension Name="Diameter">{diameter}2.5</Dimension>
            <Dimension Name="ModifiedDiameter">&lt;MOD-DIAM&gt;3.18</Dimension>
            <Dimension Name="Enabled">true</Dimension>
            <Dimension Name="Expression">D1@Sketch1 * 2</Dimension>
            <Dimension Name="Length">0.5in</Dimension>
            <Dimension Name="Radius">R0.5</Dimension>
            <Dimension Name="Ratio">1.25</Dimension>
        </Feature></Keywords>"#,
        degree = '\u{00b0}',
        diameter = '\u{2300}',
    );
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        keywords.as_bytes(),
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let parameters = &decoded.ir().design.parameters;
    assert_eq!(parameters.len(), 10, "{parameters:#?}");
    assert!(parameters.iter().all(|parameter| parameter.owner.is_none()));
    for (name, expected) in [
        ("Angle", std::f64::consts::FRAC_PI_2),
        ("DisplayAngle", std::f64::consts::FRAC_PI_4),
        ("Length", 12.7),
    ] {
        let parameter = parameter(decoded.ir(), name);
        assert!(
            matches!(parameter.value, Some(ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_VALUE),
            "{parameter:?}"
        );
    }
    assert_eq!(
        parameter(decoded.ir(), "Enabled").value,
        Some(ParameterValue::Boolean(true))
    );
    let native = sldprt_native(decoded.ir());
    let record = &native.feature_histories[0].features[0];
    for (name, value) in [
        ("Count", "4"),
        ("Diameter", "⌀2.5"),
        ("ModifiedDiameter", "<MOD-DIAM>3.18"),
        ("Expression", "D1@Sketch1 * 2"),
        ("Radius", "R0.5"),
        ("Ratio", "1.25"),
    ] {
        assert_eq!(record.parameters[name], value);
    }
    let report = cadmpeg_check::validate::validate_neutral(decoded.ir()).unwrap();
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

#[test]
fn parameter_references_distinguish_reserved_expression_syntax() {
    use cadmpeg_ir::design::{
        dimension::RefTarget,
        expr::{Expression, ExpressionToken},
        parameter::ParameterDefinition,
    };
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Equations" Type="EquationDriven" id="7"><Dimension Name="sin">1</Dimension><Dimension Name="pi">2</Dimension><Dimension Name="iif">3</Dimension><Dimension Name="Width">4mm</Dimension><Dimension Name="Driven">sin(30deg) + pi + iif(Width = 4mm, 1, 2) + &quot;sin&quot; + &quot;pi&quot; + &quot;iif&quot;</Dimension></Feature></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let expected = ["Width", "sin", "pi", "iif"].map(|name| parameter(ir, name).id.clone());
    let ParameterDefinition::Expression(Expression::Source { tokens, .. }) =
        &parameter(ir, "Driven").definition
    else {
        panic!("source expression")
    };
    let references = tokens
        .iter()
        .filter_map(|token| match token {
            ExpressionToken::Reference(reference) => match &reference.target {
                RefTarget::Parameter(id) => Some(id.clone()),
                RefTarget::External { .. } => None,
            },
            ExpressionToken::Text(_) => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(references, expected);
}

#[test]
fn decode_evaluates_parameter_dependency_expressions() {
    use cadmpeg_ir::design::{
        dimension::RefTarget,
        expr::{Expression, ExpressionToken},
        parameter::{ParameterDefinition, ParameterValue},
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Equations" Type="EquationDriven" id="7"><Dimension Name="Width">4mm</Dimension><Dimension Name="Copies">3</Dimension><Dimension Name="Double width">Width * 2</Dimension><Dimension Name="Per copy">&quot;Double width&quot; / Copies</Dimension><Dimension Name="Forward">Later + 1mm</Dimension><Dimension Name="Later">2mm</Dimension><Dimension Name="Scientific">1e-3 * Width</Dimension><Dimension Name="Mixed units">1ft + 1in + 1mil + 1uin + 1um + 1nm + 1&#197;</Dimension><Dimension Name="Power">2^3^2</Dimension><Dimension Name="Sine">sin(30deg)</Dimension><Dimension Name="Inverse sine">arcsin(0.5)</Dimension><Dimension Name="Absolute">abs(-2mm)</Dimension><Dimension Name="Root">sqr(9)</Dimension><Dimension Name="Sign negative">sgn(-2)</Dimension><Dimension Name="Sign zero">sgn(0)</Dimension><Dimension Name="Sign positive">sgn(2)</Dimension><Dimension Name="Pi">pi</Dimension><Dimension Name="Conditional">iif(Width >= 4mm, Width * 2, 1mm)</Dimension><Dimension Name="Leading equals">=iif(Copies&lt;&gt;3, 1, 2)</Dimension><Dimension Name="Comparison">Width = 4mm</Dimension><Dimension Name="Invalid">Width + Copies</Dimension><Dimension Name="Invalid area">Width^2</Dimension><Dimension Name="Invalid branches">iif(true, Width, Copies)</Dimension><Dimension Name="Invalid nested domain">sgn(arcsin(2))</Dimension></Feature></Keywords>"#,
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let native = sldprt_native(ir);
    let expressions = &native.feature_histories[0].features[0].parameters;
    assert_eq!(ir.design.parameters.len(), expressions.len());
    for (name, source) in [
        ("Double width", "Width * 2"),
        ("Per copy", "\"Double width\" / Copies"),
        ("Forward", "Later + 1mm"),
        ("Power", "2^3^2"),
        ("Invalid nested domain", "sgn(arcsin(2))"),
    ] {
        assert_eq!(expressions[name], source);
        let ParameterDefinition::Expression(Expression::Source { .. }) =
            &parameter(ir, name).definition
        else {
            panic!("{name}: source expression")
        };
    }
    let forward = parameter(ir, "Forward");
    let later = parameter(ir, "Later");
    let ParameterDefinition::Expression(Expression::Source { tokens, .. }) = &forward.definition
    else {
        panic!("forward expression")
    };
    assert!(tokens.iter().any(|token| matches!(token, ExpressionToken::Reference(reference) if reference.target == RefTarget::Parameter(later.id.clone()))));
    assert!(matches!(later.value, Some(ParameterValue::Number(value)) if value.get() == 2.0));
    assert_eq!(forward.value, None);
    let note = decoded
        .report()
        .losses
        .iter()
        .find(|loss| {
            loss.code == crate::loss::SldprtLossCode::DesignParameterValueUnread.kind()
                && loss.message.contains("equation the source does not cache")
        })
        .expect("uncached equation values are reported");
    assert!(note.message.contains(forward.id.as_str()));
    let findings = cadmpeg_check::validate::validate_neutral(ir)
        .unwrap()
        .findings;
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn decode_projects_evaluated_equations_into_feature_semantics() {
    use cadmpeg_ir::design::{
        dimension::{Dimension, RefTarget},
        expr::{Expression, ExpressionToken},
        feature::FeatureOperation,
        ops::shared::{Limit, Span},
        parameter::{ParameterDefinition, ParameterValue},
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Equation boss" Type="BossExtrude" id="7" Operation="Join" EndCondition="Blind"><Dimension Name="Base">4mm</Dimension><Dimension Name="Depth">Base * 2</Dimension></Extrusion></Keywords>"#,
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let ir = decoded.ir();
    let boss = feature(ir, "Equation boss");
    let FeatureOperation::Extrude(extrude) = &boss.definition.operation else {
        panic!("extrude")
    };
    let Some(Span::Between { end, .. }) = &extrude.span else {
        panic!("span")
    };
    let Limit::Amount(Dimension::Parameter(id)) = &**end else {
        panic!("depth")
    };
    let depth = parameter(ir, "Depth");
    let base = parameter(ir, "Base");
    assert_eq!(id, &depth.id);
    let ParameterDefinition::Expression(Expression::Source { tokens, .. }) = &depth.definition
    else {
        panic!("source equation")
    };
    assert!(tokens.iter().any(|token| matches!(token, ExpressionToken::Reference(reference) if reference.target == RefTarget::Parameter(base.id.clone()))));
    assert!(matches!(base.value, Some(ParameterValue::Number(value)) if value.get() == 4.0));
    assert_eq!(depth.value, None);
    let native = &sldprt_native(decoded.ir()).feature_histories[0].features[0];
    assert_eq!(native.parameters["Depth"], "Base * 2");

    decoded
        .ir_mut()
        .design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Equation boss"))
        .unwrap()
        .name = Some("Renamed equation boss".into());
    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    assert_eq!(
        sldprt_native(regenerated.ir()).feature_histories[0].features[0].parameters["Depth"],
        "Base * 2"
    );
    let FeatureOperation::Extrude(extrude) = &feature(regenerated.ir(), "Renamed equation boss")
        .definition
        .operation
    else {
        panic!("extrude")
    };
    assert!(
        matches!(&extrude.span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::Amount(Dimension::Parameter(_))))
    );
}

#[test]
fn equations_container_projects_a_typed_tree_node_owning_global_parameters() {
    use cadmpeg_ir::design::{
        dimension::RefTarget,
        expr::{Expression, ExpressionToken},
        parameter::{ParameterDefinition, ParameterValue},
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Equations" Type="EquationDriven" id="7"><Dimension Name="Width">4mm</Dimension></Feature><Extrusion Name="Equation boss" Type="BossExtrude" id="8" Operation="Join" EndCondition="Blind"><Dimension Name="Depth">Width * 2</Dimension></Extrusion></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let ir = decoded.ir();
    let width = parameter(ir, "Width");
    assert_eq!(width.owner, None);
    assert!(matches!(width.value, Some(ParameterValue::Number(value)) if value.get() == 4.0));
    let depth = parameter(ir, "Depth");
    let ParameterDefinition::Expression(Expression::Source { tokens, .. }) = &depth.definition
    else {
        panic!("source equation")
    };
    assert!(tokens.iter().any(|token| matches!(token, ExpressionToken::Reference(reference) if reference.target == RefTarget::Parameter(width.id.clone()))));
    assert_eq!(depth.value, None);
    let native = sldprt_native(ir);
    assert_eq!(
        native.feature_histories[0].features[0].parameters["Width"],
        "4mm"
    );
    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "Width",
        6.0,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let depth = parameter(regenerated.ir(), "Depth");
    assert_eq!(depth.value, None);
    let native = sldprt_native(regenerated.ir());
    assert_eq!(
        native.feature_histories[0].features[0].parameters["Width"],
        "6mm"
    );
    assert_eq!(
        native.feature_histories[0].features[1].parameters["Depth"],
        "Width * 2"
    );
}

#[test]
fn decode_applies_owned_feature_units_to_resolved_scalar() {
    use cadmpeg_ir::design::parameter::{ParameterOwner, ParameterValue};
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Fillet Name="Round1" Type="Fillet"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload_with_names(&[0], &["Round1", "D1"]),
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let feature = feature(decoded.ir(), "Round1");
    let parameter = parameter(decoded.ir(), "D1");
    assert_eq!(
        parameter.owner,
        Some(ParameterOwner::Feature(feature.id.clone()))
    );
    assert!(matches!(parameter.value, Some(ParameterValue::Number(value)) if value.get() == 25.0));
    assert!(parameter.native_ref.is_some());
}

#[test]
fn configuration_lanes_state_parameter_values_and_their_dependents() {
    use cadmpeg_ir::design::{
        dimension::RefTarget,
        expr::{Expression, ExpressionToken},
        parameter::{ParameterDefinition, ParameterValue},
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default" SourceIndex="0"/><Configuration Name="Large" SourceIndex="1"/><Fillet Name="Round1" Type="Fillet"><Dimension Name="D1">30mm</Dimension><Dimension Name="D2">D1 * 2</Dimension></Fillet></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload_with_names_relation_and_scalar(
            &[0],
            &["Round1", "D1"],
            "sgPntPntDist",
            0.025,
        ),
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-1-ResolvedFeatures",
        &resolved_features_payload_with_names_relation_and_scalar(
            &[0],
            &["Round1", "D1"],
            "sgPntPntDist",
            0.050,
        ),
    ));

    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Default"/></swSolidWorks>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    let d1 = parameter(ir, "D1");
    let d2 = parameter(ir, "D2");
    assert!(
        matches!(d1.value, Some(ParameterValue::Number(value)) if value.get() == 25.0),
        "D1: {d1:#?}"
    );
    let large = ir
        .design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Large")
        })
        .unwrap();
    let own = large.overrides.parameters.get(&d1.id).expect("large D1");
    assert!(
        matches!(own.value, Some(ParameterValue::Number(value)) if value.get() == 50.0),
        "override: {own:#?}"
    );
    assert_eq!(d2.value, None);
    let ParameterDefinition::Expression(Expression::Source { tokens, .. }) = &d2.definition else {
        panic!("D2 expression")
    };
    assert!(tokens.iter().any(|token| matches!(token, ExpressionToken::Reference(reference) if reference.target == RefTarget::Parameter(d1.id.clone()))));
    let report = cadmpeg_check::validate::validate_neutral(ir).unwrap();
    assert!(report.findings.is_empty(), "{:?}", report.findings);
    let native = sldprt_native(ir);
    let source_feature = &native.feature_histories[0].features[0];
    assert_eq!(source_feature.parameters["D1"], "30mm");
    assert_eq!(source_feature.parameters["D2"], "D1 * 2");
    let round_trip: Vec<cadmpeg_ir::design::configuration::DesignConfiguration> =
        serde_json::from_str(&json::to_string(&ir.design.configurations).unwrap()).unwrap();
    assert_eq!(round_trip, ir.design.configurations);
}

#[test]
fn decode_separates_document_expression_from_evaluated_feature_scalar() {
    use cadmpeg_ir::design::{
        dimension::Dimension,
        feature::FeatureOperation,
        ops::shared::{Limit, Span},
        parameter::{ParameterOwner, ParameterValue},
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="42"><Dimension Name="D1">2.5</Dimension></Extrusion></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload_with_names(&[0], &["Boss", "D1"]),
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let feature = feature(ir, "Boss");
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("extrude")
    };
    let Some(Span::Between { end, .. }) = &extrude.span else {
        panic!("span")
    };
    let Limit::Amount(Dimension::Parameter(bound)) = &**end else {
        panic!("end")
    };
    let parameter = parameter(ir, "D1");
    assert_eq!(bound, &parameter.id);
    assert_eq!(
        parameter.owner,
        Some(ParameterOwner::Feature(feature.id.clone()))
    );
    assert!(matches!(parameter.value, Some(ParameterValue::Number(value)) if value.get() == 25.0));
    assert!(parameter.native_ref.is_some());
    let native = sldprt_native(ir);
    let record = &native.feature_histories[0].features[0];
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(record.id.as_str())
    );
    assert_eq!(record.parameters["D1"], "2.5");
}

#[test]
fn decode_names_a_constant_feature_dimension_nested_too_deep_to_value() {
    let mut source = sldprt_with_body(&triangle_body());
    let text = format!("{}2*3", "-".repeat(65));
    let keywords = format!(
        r#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="2"><Dimension Name="Deep">{text}</Dimension></Extrusion></Keywords>"#
    );
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        keywords.as_bytes(),
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let deep = parameter(decoded.ir(), "Deep");

    assert_eq!(deep.value, None);
    assert!(decoded.report().losses.iter().any(|loss| loss.code
        == crate::loss::SldprtLossCode::DesignParameterValueUnread.kind()
        && loss.message.contains(deep.id.as_str())));
}
