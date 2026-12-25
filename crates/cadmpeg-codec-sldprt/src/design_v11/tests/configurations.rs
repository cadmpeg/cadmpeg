// SPDX-License-Identifier: Apache-2.0
//! The design configurations of a part (§5.11) and what a CADIR write of
//! them keeps.

use super::parameters::parameter_named;
use super::*;
use crate::design_read::parameters::ParameterValue as Stored;
use crate::design_v11::configurations::definitions::Stated;
use crate::test_support::design;
use crate::test_support::end_spec::dimensioned_end_spec;
use crate::test_support::history::with_history;

use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides, ParameterOverride};
use cadmpeg_ir::design::construction::{AxisValue, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, Revolve};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Targets};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use crate::test_support::cadir::round_trip;
use crate::test_support::history::{
    resolved_feature_classes_with_ids, resolved_feature_objects,
    resolved_features_payload_with_names_relation_and_scalar,
};

const EPS_VALUE: f64 = 1.0e-9;

/// A `Contents/SolidWorks` block whose active configuration is `active`.
fn active_configuration(active: &str) -> Vec<u8> {
    make_block(
        0x43,
        "Contents/SolidWorks",
        format!(r#"<swSolidWorks><swModel swConfigurationName="{active}"/></swSolidWorks>"#)
            .as_bytes(),
    )
}

/// A part with the configurations `Default` and `Long`, no feature, and the
/// active configuration `active`.
fn without_features(active: &str) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let mut source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Bracket">
            <Configuration Name="Default" SourceIndex="0"/>
            <Configuration Name="Long" SourceIndex="1"/>
        </Keywords>"#,
        &[],
    );
    source.extend(active_configuration(active));
    decoded(&source)
}

/// The document of the part `source`, and its losses.
fn decoded(source: &[u8]) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    (result.ir().clone(), result.report().losses.clone())
}

fn named<'a>(ir: &'a CadIr, name: &str) -> &'a DesignConfiguration {
    ir.design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|stored| stored == name)
        })
        .unwrap()
}

#[test]
fn the_configurations_of_a_part_with_no_feature_are_those_of_its_scope() {
    let (ir, _) = without_features("Default");
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope: {:#?}", ir.design.scopes);
    };
    assert!(scope.roots.is_empty());
    assert!(scope.current.is_empty());
    let bodies = body_ids(&ir);
    assert!(!bodies.is_empty());
    assert_eq!(
        scope
            .unproduced
            .iter()
            .map(|body| body.as_str().to_owned())
            .collect::<Vec<_>>(),
        bodies
    );
    assert_eq!(ir.design.configurations.len(), 2);
    assert_eq!(
        scope.active_configuration.as_ref(),
        Some(&named(&ir, "Default").id)
    );
    assert_no_design_findings(&ir);

    let read = round_trip(&ir);
    assert_eq!(read.design.configurations, ir.design.configurations);
    assert_eq!(read.design.scopes, ir.design.scopes);
}

#[test]
fn configurations_whose_active_one_does_not_resolve_are_named_in_a_note() {
    let (ir, losses) = without_features("Missing");
    assert!(ir.design.configurations.is_empty());
    let [message] = losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::DesignConfigurationActiveUnread.kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>()[..]
    else {
        panic!("one note: {losses:#?}");
    };
    let native = crate::test_support::native::sldprt_native(&ir);
    for configuration in native
        .feature_histories
        .iter()
        .flat_map(|history| &history.configurations)
    {
        let id = crate::history::project::neutral_configuration_id(&configuration.id).unwrap();
        assert!(message.contains(id.as_str()), "{message}");
    }
    assert!(message.starts_with("2 configurations"), "{message}");
}

/// The configurations of [`with_configured_radius`], in lane order.
const CONFIGURATIONS: [&str; 3] = ["Default", "Large", "Twin"];

/// A part whose fillet radius `D1` the history states as `text`, with `D2`
/// defined as `D1 * 2`, and whose leading [`CONFIGURATIONS`], of which
/// `Default` is the active one, store `D1` as `radii` metres in their own
/// lanes.
fn with_configured_radius(text: &str, radii: &[f64]) -> CadIr {
    let mut source = sldprt_with_body(&triangle_body());
    let mut configurations = String::new();
    for name in &CONFIGURATIONS[..radii.len()] {
        configurations.push_str(r#"<Configuration Name=""#);
        configurations.push_str(name);
        configurations.push_str(r#""/>"#);
    }
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        format!(r#"<Keywords>{configurations}<Fillet Name="Round1" Type="Fillet"><Dimension Name="D1">{text}</Dimension><Dimension Name="D2">D1 * 2</Dimension></Fillet></Keywords>"#).as_bytes(),
    ));
    for (lane, &radius) in radii.iter().enumerate() {
        source.extend(make_block(
            0x45,
            &format!("Contents/Config-{lane}-ResolvedFeatures"),
            &resolved_features_payload_with_names_relation_and_scalar(
                &[0],
                &["Round1", "D1"],
                "sgPntPntDist",
                radius,
            ),
        ));
    }
    source.extend(active_configuration("Default"));
    decode(&source)
}

#[test]
fn a_dimension_another_configuration_stores_apart_is_an_override_of_it() {
    let ir = with_configured_radius("30mm", &[0.025, 0.050]);
    let parameter = |name: &str| {
        ir.design
            .parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap()
    };
    let (radius, doubled) = (parameter("D1"), parameter("D2"));
    assert!(named(&ir, "Default").overrides.parameters.is_empty());
    let overrides = &named(&ir, "Large").overrides.parameters;
    assert_eq!(overrides.len(), 1, "{overrides:#?}");

    let literal = &overrides[&radius.id];
    let Some(Expression::Neutral(Neutral(Node::Number { value, unit }))) = &literal.expression
    else {
        panic!("a literal: {literal:#?}");
    };
    assert!((value.get() - 50.0).abs() < EPS_VALUE);
    assert_eq!(*unit, UnitSymbol::Mm.into());
    let Some(ParameterValue::Number(cached)) = &literal.value else {
        panic!("a number: {literal:#?}");
    };
    assert!((cached.get() - 50.0).abs() < EPS_VALUE);

    assert!(!overrides.contains_key(&doubled.id));
    assert_eq!(
        radius.value,
        Some(ParameterValue::Number(
            cadmpeg_ir::scalar::FiniteReal::new(25.0).unwrap()
        ))
    );
    assert_no_design_findings(&ir);

    let read = round_trip(&ir);
    assert_eq!(read.design.configurations, ir.design.configurations);
}

/// `Twin` stores the active configuration's radius, which differs from the
/// history's text at the literal's digits, and states no override; `Large`
/// stores another radius and states one.
#[test]
fn a_configuration_storing_the_active_configurations_values_states_no_override() {
    let active = 0.012_345_666_666_666_7;
    let ir = with_configured_radius("12.34567mm", &[active, 0.05, active]);
    let radius = parameter_named(&ir, "D1");
    let native = crate::test_support::native::sldprt_native(&ir);
    assert!(native
        .feature_input_lanes
        .iter()
        .any(|lane| lane.configuration.as_deref() == Some("2")
            && lane
                .scalars
                .iter()
                .any(|scalar| scalar.value.unwrap().get() == active
                    && lane
                        .names
                        .iter()
                        .any(|name| name.id == scalar.name && name.value == "D1"))));
    assert!(named(&ir, "Default").overrides.parameters.is_empty());
    assert!(named(&ir, "Large")
        .overrides
        .parameters
        .contains_key(&radius.id));
    let overrides = &named(&ir, "Twin").overrides.parameters;
    assert!(overrides.is_empty(), "{overrides:#?}");
}

fn length(value: f64) -> Stored {
    Stored::Length(cadmpeg_ir::scalar::Length::new(value).unwrap())
}

fn number(value: f64) -> ParameterValue {
    ParameterValue::Number(cadmpeg_ir::scalar::FiniteReal::new(value).unwrap())
}

fn millimetres(value: f64) -> Expression {
    Expression::Neutral(Neutral(
        Node::literal(value, UnitSymbol::Mm.into()).unwrap(),
    ))
}

fn project_samples(
    ir: &mut CadIr,
    values: &[(&str, &[(&str, Stored)])],
) -> (DesignConfiguration, Vec<cadmpeg_ir::report::loss::LossNote>) {
    use super::super::configurations::{values::project, Configurations};

    let mut read = crate::design_read::ConfigurationValues::new();
    let mut samples = crate::history::configuration::ConfigurationSamples::new();
    for &(configuration, values) in values {
        let parameters = values
            .iter()
            .map(|(name, value)| (parameter_named(ir, name).id.clone(), value.clone()))
            .collect::<std::collections::BTreeMap<_, _>>();
        let lane = named(ir, configuration);
        samples.insert(lane.id.clone(), parameters.keys().cloned().collect());
        read.insert(lane.id.clone(), parameters);
    }
    let mut configurations = Configurations {
        records: ir
            .design
            .configurations
            .iter()
            .cloned()
            .map(|mut record| {
                record.overrides = Overrides::default();
                record
            })
            .collect(),
        active: ir.design.scopes[0].active_configuration.clone(),
    };
    let losses = project(
        &mut configurations,
        &read,
        &samples,
        &mut ir.design.parameters,
        Some(UnitSymbol::Mm),
    );
    ir.design.configurations = configurations.records;
    super::super::state_samples(ir, &read, &samples);
    (named(ir, "Large").clone(), losses)
}

#[test]
fn a_stored_result_overrides_the_expression_evaluated_with_the_alternate_inputs() {
    for (driving, result) in [(25.0, 70.0), (50.0, 50.0), (50.0, 70.0)] {
        let mut ir = with_configured_radius("30mm", &[0.025, 0.025]);
        let (large, losses) = project_samples(
            &mut ir,
            &[
                ("Default", &[("D1", length(25.0)), ("D2", length(50.0))]),
                ("Large", &[("D1", length(driving)), ("D2", length(result))]),
            ],
        );
        let radius = parameter_named(&ir, "D1");
        assert_eq!(radius.value, Some(number(25.0)));
        assert_eq!(
            large.overrides.parameters.contains_key(&radius.id),
            driving != 25.0
        );
        let entry = &large.overrides.parameters[&parameter_named(&ir, "D2").id];
        assert_eq!(entry.expression, Some(millimetres(result)));
        assert_eq!(entry.value, Some(number(result)));
        assert!(losses.is_empty(), "{losses:#?}");
    }
}

#[test]
fn an_incompatible_value_repeats_the_base_when_the_inherited_result_agrees() {
    for (driving, reading, unread) in [(25.0, 50, false), (25.0, 70, true), (50.0, 50, true)] {
        let mut ir = with_configured_radius("25mm", &[0.025, 0.025]);
        let (large, losses) = project_samples(
            &mut ir,
            &[
                (
                    "Default",
                    &[("D1", length(25.0)), ("D2", Stored::Integer(50))],
                ),
                (
                    "Large",
                    &[("D1", length(driving)), ("D2", Stored::Integer(reading))],
                ),
            ],
        );
        assert!(!large
            .overrides
            .parameters
            .contains_key(&parameter_named(&ir, "D2").id));
        assert_eq!(losses.len(), usize::from(unread), "{losses:#?}");
    }
}

#[test]
fn a_missing_intermediate_sample_uses_its_inherited_expression() {
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    use cadmpeg_ir::design::expr::AddOp;
    use cadmpeg_ir::design::parameter::ParameterDefinition;

    let mut ir = with_configured_radius("10mm", &[0.010, 0.020]);
    let b = parameter_named(&ir, "D2");
    let mut c = b.clone();
    c.id =
        cadmpeg_ir::design::ids::ParameterId::mint("sldprt:model:parameter#dependent-C").unwrap();
    c.name = Some(cadmpeg_core::nonblank_literal!("C"));
    let step = Node::literal(1.0, UnitSymbol::Mm.into()).unwrap();
    c.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::add(
        Node::Reference(ParameterRef {
            target: RefTarget::Parameter(b.id.clone()),
            through: None,
        }),
        AddOp::Add,
        step,
    ))));
    c.value = Some(number(21.0));
    ir.design.parameters.insert(0, c);
    let (large, losses) = project_samples(
        &mut ir,
        &[
            (
                "Default",
                &[
                    ("D1", length(10.0)),
                    ("D2", length(20.0)),
                    ("C", length(21.0)),
                ],
            ),
            ("Large", &[("D1", length(20.0)), ("C", length(41.0))]),
        ],
    );
    let overrides = &large.overrides.parameters;
    assert_eq!(overrides.len(), 2, "{overrides:#?}");
    assert!(overrides.contains_key(&parameter_named(&ir, "D1").id));
    assert_eq!(
        overrides[&parameter_named(&ir, "C").id],
        ParameterOverride {
            expression: None,
            value: Some(number(41.0)),
        }
    );
    assert!(losses.is_empty(), "{losses:#?}");
}

/// `D2` is driven geometry and `C` is `D2` and 1 mm. A configuration that
/// stores no `D2` can still have another one.
#[test]
fn a_driven_value_of_the_base_does_not_give_another_configuration_an_expression() {
    use cadmpeg_ir::design::parameter::ParameterDefinition;

    let part = || {
        let mut ir = with_configured_radius("10mm", &[0.010, 0.010]);
        let id = parameter_named(&ir, "D2").id.clone();
        let mut after = parameter_named(&ir, "D2").clone();
        after.id =
            cadmpeg_ir::design::ids::ParameterId::mint("sldprt:model:parameter#after-D2").unwrap();
        after.name = Some(cadmpeg_core::nonblank_literal!("C"));
        after.definition =
            ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::add(
                Node::Reference(cadmpeg_ir::design::dimension::ParameterRef {
                    target: cadmpeg_ir::design::dimension::RefTarget::Parameter(id.clone()),
                    through: None,
                }),
                cadmpeg_ir::design::expr::AddOp::Add,
                Node::literal(1.0, UnitSymbol::Mm.into()).unwrap(),
            ))));
        after.value = Some(number(21.0));
        let parameters = &mut ir.design.parameters;
        let measured = parameters.iter_mut().find(|record| record.id == id);
        let measured = measured.unwrap();
        measured.definition = ParameterDefinition::Driven;
        measured.value = Some(number(20.0));
        parameters.push(after);
        ir
    };
    let base = ("Default", &[("D2", length(20.0)), ("C", length(21.0))][..]);
    let value = |value: f64| ParameterOverride {
        expression: None,
        value: Some(number(value)),
    };

    let mut ir = part();
    let (large, losses) = project_samples(&mut ir, &[base, ("Large", &[("C", length(31.0))])]);
    let after = parameter_named(&ir, "C").id.clone();
    assert_eq!(
        large.overrides.parameters,
        [(after.clone(), value(31.0))].into()
    );
    assert_eq!(losses.len(), 1, "{losses:#?}");

    let mut ir = part();
    let stored = [("D2", length(30.0)), ("C", length(31.0))];
    let (large, losses) = project_samples(&mut ir, &[base, ("Large", &stored)]);
    let measured = parameter_named(&ir, "D2").id.clone();
    assert_eq!(
        large.overrides.parameters,
        [(measured, value(30.0)), (after, value(31.0))].into()
    );
    assert!(losses.is_empty(), "{losses:#?}");

    let mut ir = part();
    let stored = [("D2", length(20.0)), ("C", length(21.0))];
    let (large, losses) = project_samples(&mut ir, &[base, ("Large", &stored)]);
    assert_eq!(large.overrides.parameters, [].into());
    assert!(losses.is_empty(), "{losses:#?}");
}

#[test]
fn an_unread_expression_preserves_the_sample_as_a_charged_cache() {
    use cadmpeg_ir::design::expr::{ExpressionDialect, ExpressionToken};
    use cadmpeg_ir::design::parameter::ParameterDefinition;

    let mut ir = with_configured_radius("30mm", &[0.025, 0.050]);
    let id = parameter_named(&ir, "D2").id.clone();
    ir.design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == id)
        .unwrap()
        .definition = ParameterDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::SolidWorks,
        tokens: vec![ExpressionToken::Text("\"Unresolved\" * 2".to_owned())],
        unplaced: Vec::new(),
    });
    let (large, losses) = project_samples(&mut ir, &[("Large", &[("D2", length(70.0))])]);
    let entry = &large.overrides.parameters[&id];
    assert_eq!(entry.expression, None);
    assert_eq!(entry.value, Some(number(70.0)));
    let [loss] = losses.as_slice() else {
        panic!("{losses:#?}")
    };
    assert_eq!(
        loss.code,
        SldprtLossCode::DesignConfigurationParameterUnread.kind()
    );
    assert!(loss.message.contains(large.id.as_str()));
    assert!(loss.message.contains(id.as_str()));
}

#[test]
fn disjoint_lane_names_share_the_combined_parameter_identities() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default"/><Configuration Name="Large"/>
            <Fillet Name="Round1" Type="Fillet"/></Keywords>"#,
    ));
    for (lane, scalar) in [(0, 0.025), (1, 0.070)] {
        let mut payload = resolved_features_payload_with_names_relation_and_scalar(
            &[0],
            &["Round1", "D1"],
            "moLengthParameter_c",
            scalar,
        );
        if lane == 1 {
            let name = [0xff, 0xfe, 0xff, 2, b'D', 0, b'1', 0];
            let at = payload
                .windows(name.len())
                .position(|part| part == name)
                .unwrap();
            payload[at + 6] = b'2';
        }
        source.extend(make_block(
            0x45,
            &format!("Contents/Config-{lane}-ResolvedFeatures"),
            &payload,
        ));
    }
    source.extend(active_configuration("Default"));
    let ir = decode(&source);
    let d1 = &parameter_named(&ir, "D1").id;
    let d2 = &parameter_named(&ir, "D2").id;
    assert_eq!(parameter_named(&ir, "D1").value, Some(number(25.0)));
    assert_eq!(parameter_named(&ir, "D2").value, None);
    assert!(matches!(&parameter_named(&ir, "D2").definition,
        cadmpeg_ir::design::parameter::ParameterDefinition::Expression(Expression::Source { tokens, .. }) if tokens.is_empty()));
    assert_eq!(
        named(&ir, "Large")
            .overrides
            .parameters
            .get(d2)
            .unwrap_or_else(|| panic!(
                "D2: {:#?}; overrides: {:#?}",
                parameter_named(&ir, "D2"),
                named(&ir, "Large").overrides.parameters
            ))
            .value,
        Some(number(70.0))
    );
    assert!(!named(&ir, "Large").overrides.parameters.contains_key(d1));
    assert_no_design_findings(&ir);
    assert_eq!(
        round_trip(&ir).design.configurations,
        ir.design.configurations
    );
}

/// A part with the Keywords `keywords` whose configurations 0 and 1 hold the resolved features
/// `lanes`, of which `active` is the active one.
fn with_configured_lanes(
    active: &str,
    keywords: &[u8],
    lanes: [Vec<u8>; 2],
) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", keywords));
    for (lane, mut payload) in lanes.into_iter().enumerate() {
        payload.resize(payload.len() + 200, 0);
        source.extend(make_block(
            0x45,
            &format!("Contents/Config-{lane}-ResolvedFeatures"),
            &payload,
        ));
    }
    source.extend(active_configuration(active));
    decoded(&source)
}

/// A part whose configurations `Default` and `Long`, of which `active` is the
/// active one, each end the extrude `Boss` in their own lane as `codes` state:
/// `0` at its depth, `1` through all.
fn with_configured_end(
    active: &str,
    codes: [u8; 2],
) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let lanes = codes.map(|code| {
        let mut payload = resolved_feature_classes_with_ids(&[("moExtrusion_c", "Boss", 7)]);
        payload.extend_from_slice(&end_spec(code));
        payload
    });
    with_configured_lanes(
        active,
        br#"<Keywords Name="Bracket">
            <Configuration Name="Default" SourceIndex="0"/>
            <Configuration Name="Long" SourceIndex="1"/>
            <Extrusion Name="Boss" Type="BossExtrude" id="7">
                <Dimension Name="Depth">10mm</Dimension>
            </Extrusion>
        </Keywords>"#,
        lanes,
    )
}

/// The end spec of an extrude in one direction, which ends as `code` states.
fn end_spec(code: u8) -> Vec<u8> {
    dimensioned_end_spec(0, &[(4, 1), (18, code)])
}

/// The limit at the end of the extrude that `definition` states.
fn end(definition: &FeatureDefinition) -> &Limit<Length> {
    let FeatureOperation::Extrude(extrude) = &definition.operation else {
        panic!("an extrude: {definition:#?}");
    };
    let Some(Span::Between { end, .. }) = &extrude.span else {
        panic!("a span between two limits: {:?}", extrude.span);
    };
    end
}

/// Where the lanes of the configurations end an extrude otherwise, its base
/// definition ends as the lane of the active configuration states, and the
/// other configuration ends it as its own lane states.
#[test]
fn an_extrude_ends_as_the_lane_of_each_configuration_states() {
    for (active, other) in [("Default", "Long"), ("Long", "Default")] {
        let (ir, losses) = with_configured_end(active, [0, 1]);
        let boss = design::feature(&ir, "Boss");
        let depth = ir
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.name.as_ref().is_some_and(|name| *name == "Depth"));
        let limit = |name: &str| match name {
            "Default" => Limit::Amount(Dimension::Parameter(depth.unwrap().id.clone())),
            _ => Limit::ThroughAll,
        };
        assert_eq!(end(&boss.definition), &limit(active));
        assert!(named(&ir, active).overrides.features.is_empty());
        let own = &named(&ir, other).overrides.features[&boss.id];
        assert_eq!(own.suppressed, None);
        assert_eq!(end(own.definition.as_ref().unwrap()), &limit(other));
        let unstated = SldprtLossCode::DesignConfigurationDefinitionUnstated;
        assert!(noted(&losses, unstated).is_none(), "{losses:#?}");
        assert_no_design_findings(&ir);
    }
}

/// A lane that holds an extrude whose end is not read gives it no end, and the
/// extrude is named.
#[test]
fn an_end_that_a_lane_holds_unread_is_named_and_not_stated() {
    let (ir, losses) = with_configured_end("Default", [0, 9]);
    let long = named(&ir, "Long");
    assert!(long.overrides.features.is_empty());
    let unstated = SldprtLossCode::DesignConfigurationDefinitionUnstated;
    let note = noted(&losses, unstated).unwrap();
    let boss = design::feature(&ir, "Boss").id.as_str();
    assert!(
        note.message.ends_with(&format!("{boss} in {}", long.id)),
        "{note:#?}"
    );
}

/// An operation that a lane does not hold is the base's, and one that it holds
/// unread is named too.
#[test]
fn an_operation_that_a_lane_holds_unread_is_named() {
    let mut base = objects(&[], &[]);
    let operations =
        ["held", "absent", "explicit"].map(|record| (record.to_owned(), BooleanOp::Join));
    base.operations.extend(operations);
    let mut own = objects(&[], &[]);
    own.held.insert("held".to_owned());
    own.operations.insert("explicit".to_owned(), BooleanOp::Cut);
    own.inherit(&base);
    assert_eq!(own.operations["held"], BooleanOp::Join);
    assert_eq!(own.operations["absent"], BooleanOp::Join);
    assert_eq!(own.operations["explicit"], BooleanOp::Cut);
    assert_eq!(own.unread.into_iter().collect::<Vec<_>>(), ["held"]);
}

/// An operation that a lane takes from the base keeps the form code `11` cut
/// assumption of the base, and the base that restates the active lane takes its
/// assumptions with its operations.
#[test]
fn a_form_11_cut_assumption_travels_with_its_operation() {
    let mut base = objects(&[], &[]);
    base.operations.insert("cut".to_owned(), BooleanOp::Cut);
    base.form_11_cuts.insert("cut".to_owned());
    let mut own = objects(&[], &[]);
    own.inherit(&base);
    assert_eq!(own.operations["cut"], BooleanOp::Cut);
    assert!(own.form_11_cuts.contains("cut"));
    let mut stated = objects(&[], &[]);
    stated.operations.insert("cut".to_owned(), BooleanOp::Join);
    stated.inherit(&base);
    assert_eq!(stated.operations["cut"], BooleanOp::Join);
    assert!(!stated.form_11_cuts.contains("cut"));
    let mut document = objects(&[], &[]);
    document
        .operations
        .insert("cut".to_owned(), BooleanOp::Join);
    document.restate(&base);
    assert!(document.form_11_cuts.contains("cut"));
    document.restate(&stated);
    assert!(document.form_11_cuts.is_empty());
}

/// A part whose configurations `Default` and `Long`, of which `active` is the
/// active one, hold the `moICE_c` extrude `Cut` after the boss `Boss` in their
/// own lanes with the form codes `codes`. No Keywords type token states the
/// operation of `Cut`.
fn with_configured_form(
    active: &str,
    codes: [u32; 2],
) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let lanes = codes.map(|code| {
        let mut payload = resolved_feature_classes_with_ids(&[("moExtrusion_c", "Boss", 6)]);
        payload.extend_from_slice(&code.to_le_bytes());
        payload.extend_from_slice(&[0; 4]);
        payload.extend(resolved_feature_classes_with_ids(&[("moICE_c", "Cut", 7)]));
        payload.extend_from_slice(&end_spec(0));
        payload
    });
    with_configured_lanes(
        active,
        br#"<Keywords Name="Bracket">
            <Configuration Name="Default" SourceIndex="0"/>
            <Configuration Name="Long" SourceIndex="1"/>
            <Extrusion Name="Boss" Type="BossExtrude" id="6"/>
            <Extrusion Name="Cut" Type="Extrusion" id="7">
                <Dimension Name="Depth">10mm</Dimension>
            </Extrusion>
        </Keywords>"#,
        lanes,
    )
}

/// The operation of an `moICE_c` extrude whose active lane writes form code
/// `11` and whose other lane writes form code `3` is the cut of the active
/// lane, and the assumption is stated. Where the lane of form code `3` is
/// active, the extrude joins and no cut is assumed.
#[test]
fn the_active_lane_of_form_11_cuts_and_states_the_assumption() {
    let boolean = |ir: &CadIr| {
        let FeatureOperation::Extrude(extrude) = &design::feature(ir, "Cut").definition.operation
        else {
            panic!("an extrude");
        };
        extrude.output.boolean.clone()
    };
    let assumed = SldprtLossCode::FeatureExtrudeCutAssumed;
    let (ir, losses) = with_configured_form("Default", [11, 3]);
    assert!(
        matches!(
            boolean(&ir),
            Some(Boolean::Apply {
                op: BooleanOp::Cut,
                ..
            })
        ),
        "{:?}",
        boolean(&ir)
    );
    assert!(noted(&losses, assumed).is_some(), "{losses:#?}");
    let (ir, losses) = with_configured_form("Long", [11, 3]);
    assert!(
        matches!(
            boolean(&ir),
            Some(Boolean::Apply {
                op: BooleanOp::Join,
                ..
            })
        ),
        "{:?}",
        boolean(&ir)
    );
    assert!(noted(&losses, assumed).is_none(), "{losses:#?}");
}

/// The end and the operation of an extrude are stated for a configuration. A
/// parameter or a pick is neither stated nor named, and a difference that
/// `design` does not state is named: an end at a face, for which the base has
/// no pick, a depth that the lane alone holds, and a reversal.
#[test]
fn the_alternatives_of_a_lane_are_stated_and_not_its_dimensions() {
    let (ir, _) = with_configured_end("Default", [0, 1]);
    let boss = design::feature(&ir, "Boss");
    let edited = |edit: &dyn Fn(&mut Extrude)| {
        let mut feature = boss.clone();
        let FeatureOperation::Extrude(extrude) = &mut feature.definition.operation else {
            panic!("an extrude: {feature:#?}");
        };
        extrude.output.boolean = Some(applied(BooleanOp::Join));
        edit(extrude);
        feature
    };
    let ended = |limit: Limit<Length>| {
        move |extrude: &mut Extrude| {
            extrude.span = Some(Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(limit.clone()),
            });
        }
    };
    let depth = |millimetres| {
        let length = Length::new(millimetres).unwrap();
        Limit::Amount(Dimension::Literal(length))
    };
    let parameter = |extrude: &mut Extrude| {
        let id = cadmpeg_ir::design::ids::ParameterId::mint("sldprt:model:parameter#d1").unwrap();
        ended(Limit::Amount(Dimension::Parameter(id)))(extrude);
    };
    let base = edited(&ended(depth(10.0)));
    let unread = Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    };
    let face = Limit::ToGeometry {
        target: unread,
        offset: None,
        extend: None,
        far: None,
    };
    let reversed = |extrude: &mut Extrude| {
        extrude.direction = Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        });
    };
    let cut = |extrude: &mut Extrude| {
        ended(depth(10.0))(extrude);
        extrude.output.boolean = Some(applied(BooleanOp::Cut));
    };
    let both = |extrude: &mut Extrude| {
        ended(Limit::ThroughAll)(extrude);
        reversed(extrude);
    };
    let through = edited(&ended(Limit::ThroughAll));
    for (own, stated, named_in_loss) in [
        (edited(&parameter), None, false),
        (edited(&ended(depth(20.0))), None, true),
        (through.clone(), Some(&through), false),
        (edited(&cut), Some(&edited(&cut)), false),
        (edited(&ended(face)), None, true),
        (edited(&ended(Limit::Unread)), None, true),
        (edited(&both), Some(&through), true),
    ] {
        let (named, overrides) = alternatives(&ir, &base, &own);
        assert_eq!(named, named_in_loss, "{own:#?}");
        let stated = stated.map(|feature| feature.definition.clone());
        assert_eq!(overrides, stated.into_iter().collect::<Vec<_>>());
    }
}

/// Whether a feature of `ir` that the active lane states as `base`, and the
/// other as `own`, is named, and the definitions its configurations state.
fn alternatives(ir: &CadIr, base: &Feature, own: &Feature) -> (bool, Vec<FeatureDefinition>) {
    let native = crate::test_support::native::sldprt_native(ir);
    let lanes = &native.feature_input_lanes[..1];
    let mut configurations = crate::design_v11::configurations::Configurations {
        records: ir.design.configurations.clone(),
        active: Some(named(ir, "Default").id.clone()),
    };
    for record in &mut configurations.records {
        record.overrides.features.clear();
    }
    let note = crate::design_v11::configurations::definitions::project(
        &mut configurations,
        &mut [base.clone()],
        &[("Default", base), ("Long", own)].map(|(name, feature)| stated(ir, name, feature)),
        &[],
        &objects(&native.feature_histories, lanes),
        &crate::design_read::DesignRead::default(),
        &[],
    );
    let records = configurations.records.into_iter();
    let overrides = records
        .flat_map(|record| record.overrides.features.into_values())
        .map(|state| state.definition.unwrap());
    (note.is_some(), overrides.collect())
}

/// What the lane of the configuration `name` states of `feature`.
fn stated(ir: &CadIr, name: &str, feature: &Feature) -> Stated {
    Stated {
        configuration: named(ir, name).id.clone(),
        features: vec![feature.clone()],
        held: std::collections::HashSet::new(),
        unread: std::collections::HashSet::new(),
    }
}

/// An extrude whose end is another one in a configuration has there the native
/// options of that end, and a direction of a lane is none where the end has no
/// side.
#[test]
fn an_end_of_a_lane_brings_its_options_and_needs_a_side_for_its_direction() {
    let (ir, _) = with_configured_end("Default", [0, 1]);
    let boss = design::feature(&ir, "Boss");
    let offset = cadmpeg_ir::design::options::NativeOption::Length(Dimension::Literal(
        Length::new(3.0).unwrap(),
    ));
    let (mut base, mut own) = (boss.clone(), boss.clone());
    for (feature, end) in [(&mut base, true), (&mut own, false)] {
        let FeatureOperation::Extrude(extrude) = &mut feature.definition.operation else {
            panic!("an extrude: {feature:#?}");
        };
        if end {
            let option = (
                cadmpeg_ir::codec_name!("sldprt:face_offset"),
                offset.clone(),
            );
            extrude.native_options.extend([option]);
            extrude.direction = Some(ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(true)),
            });
        } else {
            let both = || Box::new(Limit::ThroughAll);
            extrude.span = Some(Span::Between {
                start: both(),
                end: both(),
            });
        }
    }
    let (named, overrides) = alternatives(&ir, &base, &own);
    assert!(!named);
    let [FeatureDefinition {
        operation: FeatureOperation::Extrude(extrude),
        ..
    }] = &overrides[..]
    else {
        panic!("one extrude: {overrides:#?}");
    };
    assert!(extrude.native_options.is_empty());
}

/// A partial revolve that turns the other way in a configuration is named, and
/// a full turn is the same either way.
#[test]
fn a_partial_turn_the_other_way_is_named() {
    let (ir, _) = with_configured_end("Default", [0, 1]);
    let boss = design::feature(&ir, "Boss");
    let FeatureOperation::Extrude(extrude) = &boss.definition.operation else {
        panic!("an extrude: {boss:#?}");
    };
    let revolve = |z: f64, angle: f64| {
        let mut feature = boss.clone();
        let angle = cadmpeg_ir::scalar::Angle::new(angle).unwrap();
        let axis = AxisValue {
            origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            direction: UnitVector3::new(Vector3::new(0.0, 0.0, z)).unwrap(),
        };
        feature.definition.operation = FeatureOperation::Revolve(Box::new(Revolve {
            profile: extrude.profile.clone(),
            loops: None,
            axis: Some(Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(axis),
                resolved_in: std::collections::BTreeMap::new(),
            }),
            span: Some(Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::Amount(Dimension::Literal(angle))),
            }),
            fit: None,
            output: extrude.output.clone(),
            native_options: cadmpeg_ir::design::options::NativeOptions::new(),
            source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
        }));
        feature
    };
    for (angle, named) in [(1.0, true), (std::f64::consts::TAU, false)] {
        let (base, own) = (revolve(1.0, angle), revolve(-1.0, angle));
        assert_eq!(alternatives(&ir, &base, &own), (named, Vec::new()));
    }
}

/// The combination of a result with bodies that are not read.
fn applied(op: BooleanOp) -> Boolean {
    Boolean::Apply {
        op,
        targets: Some(Targets::unread(Anchor::Input)),
    }
}

/// A part with the configurations `Default` and `Long`, the extrusion `Boss`
/// whose Keywords element carries `attributes`, the lane of each
/// configuration with the suppression flag of `flags`, and the active
/// configuration `active`.
fn with_suppression(
    active: &str,
    attributes: &str,
    flags: [u16; 2],
) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        format!(
            r#"<Keywords Name="Bracket">
            <Configuration Name="Default" SourceIndex="0"/>
            <Configuration Name="Long" SourceIndex="1"/>
            <Extrusion Name="Boss" Type="BossExtrude" id="7"{attributes}>
                <Dimension Name="Depth">10mm</Dimension>
            </Extrusion>
        </Keywords>"#
        )
        .as_bytes(),
    ));
    for (lane, flag) in flags.into_iter().enumerate() {
        source.extend(make_block(
            0x45,
            &format!("Contents/Config-{lane}-ResolvedFeatures"),
            &resolved_feature_objects(&[("moExtrusion_c", "Boss", 7, flag)]),
        ));
    }
    source.extend(active_configuration(active));
    decoded(&source)
}

/// The suppression that the configuration `name` states of `feature`.
fn own_suppression(ir: &CadIr, name: &str, feature: &Feature) -> Option<bool> {
    named(ir, name)
        .overrides
        .features
        .get(&feature.id)
        .and_then(|own| own.suppressed)
}

/// The base suppression is the active lane's flag, and the configuration
/// whose lane's flag differs states its own.
#[test]
fn a_lane_flag_suppresses_the_feature_in_its_configuration() {
    let (ir, _) = with_suppression("Default", "", [0, 1]);
    let boss = design::feature(&ir, "Boss");
    assert_eq!(boss.suppressed, Some(Dimension::Literal(false)));
    assert_eq!(own_suppression(&ir, "Long", boss), Some(true));
    assert_eq!(own_suppression(&ir, "Default", boss), None);

    let (ir, _) = with_suppression("Long", "", [0, 1]);
    let boss = design::feature(&ir, "Boss");
    assert_eq!(boss.suppressed, Some(Dimension::Literal(true)));
    assert_eq!(own_suppression(&ir, "Default", boss), Some(false));
    assert_eq!(own_suppression(&ir, "Long", boss), None);
}

/// A flag other than `0` or `1` is not read: the feature keeps the base
/// suppression there, and a loss names it in that configuration.
#[test]
fn an_unread_flag_keeps_the_base_suppression_and_is_named() {
    let (ir, losses) = with_suppression("Default", "", [0, 2]);
    let boss = design::feature(&ir, "Boss");
    assert_eq!(own_suppression(&ir, "Long", boss), None);
    let note = losses
        .iter()
        .find(|note| note.code == SldprtLossCode::DesignConfigurationSuppressionUnread.kind())
        .unwrap();
    let long = &named(&ir, "Long").id;
    assert!(
        note.message
            .ends_with(&format!("{} in {}", boss.id.as_str(), long.as_str())),
        "{note:#?}"
    );
}

/// A feature that the feature tree states suppressed keeps that suppression
/// where a lane states it built, and a loss names each such lane.
#[test]
fn a_lane_that_builds_a_feature_the_tree_suppresses_is_named() {
    let (ir, losses) = with_suppression("Default", r#" Suppressed="1""#, [0, 1]);
    let boss = design::feature(&ir, "Boss");
    assert_eq!(boss.suppressed, Some(Dimension::Literal(true)));
    assert_eq!(own_suppression(&ir, "Long", boss), None);
    let note = losses
        .iter()
        .find(|note| note.code == SldprtLossCode::DesignSuppressionLaneDisagreement.kind())
        .unwrap();
    let default = &named(&ir, "Default").id;
    assert!(
        note.message.starts_with("1 pairs")
            && note
                .message
                .ends_with(&format!("{} in {}", boss.id.as_str(), default.as_str())),
        "{note:#?}"
    );
}

/// A feature whose lane states another definition than the active
/// configuration's is named once, and the configuration states no override.
#[test]
fn a_definition_that_a_lane_states_otherwise_is_named_and_not_stated() {
    use cadmpeg_ir::design::feature::FeatureDefinition;

    let ir = with_configured_radius("30mm", &[0.025, 0.050, 0.025]);
    let base = design::feature(&ir, "Round1").clone();
    let other = Feature {
        definition: FeatureDefinition {
            refine: Some(true),
            ..base.definition.clone()
        },
        ..base.clone()
    };
    let project = |active: &Feature, own: &Feature| {
        let stated = [("Default", active), ("Large", own), ("Twin", active)]
            .map(|(name, feature)| stated(&ir, name, feature));
        definitions(&ir, &stated, &crate::design_read::DesignRead::default())
    };
    let large = format!(
        "{} in {}",
        base.id.as_str(),
        named(&ir, "Large").id.as_str()
    );
    for (active, own) in [(&base, &base), (&other, &other)] {
        assert_eq!(project(active, own), None);
    }
    for (active, own) in [(&base, &other), (&other, &base)] {
        let message = project(active, own).unwrap();
        assert!(
            message.starts_with("1 features") && message.ends_with(&large),
            "{message}"
        );
    }
}

/// A block instance restated as entities of its host sketch leaves the timeline and every lane
/// list built from it: with the instance before `Round1` in each lane, the lanes stay aligned with
/// the timeline, so the definitions are compared feature by feature (before, a lane one longer
/// than the timeline indexed past its end).
#[test]
fn a_restated_block_instance_leaves_every_lane_with_the_timeline() {
    use cadmpeg_ir::design::feature::FeatureDefinition;
    use cadmpeg_ir::design::ids::FeatureId;

    let ir = with_configured_radius("30mm", &[0.025, 0.050, 0.025]);
    let round = design::feature(&ir, "Round1").clone();
    let instance = Feature {
        id: FeatureId::mint("sldprt:model:feature#block-instance").unwrap(),
        ..round.clone()
    };
    let other = Feature {
        definition: FeatureDefinition {
            refine: Some(true),
            ..round.definition.clone()
        },
        ..round.clone()
    };
    let mut features = vec![instance.clone(), round.clone()];
    let mut stated =
        [("Default", &round), ("Large", &other), ("Twin", &round)].map(|(name, feature)| Stated {
            features: vec![instance.clone(), feature.clone()],
            ..stated(&ir, name, feature)
        });
    let mut active = vec![instance.clone(), round.clone()];
    let mut inferred = vec![
        (instance.id.clone(), "definition"),
        (round.id.clone(), "definition"),
    ];
    crate::design_v11::leave_timeline(
        |feature| feature == &instance.id,
        &mut features,
        &mut stated,
        &mut active,
        &mut inferred,
    );
    assert_eq!(features, std::slice::from_ref(&round));
    assert!(stated.iter().all(|lane| lane.features.len() == 1));
    assert_eq!(active, std::slice::from_ref(&round));
    assert_eq!(inferred, [(round.id.clone(), "definition")]);
    let message = definitions(&ir, &stated, &crate::design_read::DesignRead::default()).unwrap();
    let large = format!(
        "{} in {}",
        round.id.as_str(),
        named(&ir, "Large").id.as_str()
    );
    assert!(
        message.starts_with("1 features") && message.ends_with(&large),
        "{message}"
    );
}

/// The message of the note of the features of `ir` that its configurations,
/// whose lanes state `stated`, state no definition of.
fn definitions(
    ir: &CadIr,
    stated: &[Stated],
    read: &crate::design_read::DesignRead,
) -> Option<String> {
    let mut configurations = crate::design_v11::configurations::Configurations {
        records: ir.design.configurations.clone(),
        active: Some(named(ir, "Default").id.clone()),
    };
    crate::design_v11::configurations::definitions::project(
        &mut configurations,
        &mut [design::feature(ir, "Round1").clone()],
        stated,
        &[],
        &objects(&[], &[]),
        read,
        &[],
    )
    .map(|note| note.message)
}

/// A node that binds another planar, block or spatial sketch in a
/// configuration than in the active one, or that one of them binds, is named.
#[test]
fn a_sketch_that_a_configuration_binds_otherwise_is_named() {
    use crate::design_read::nodes::Role;
    use cadmpeg_ir::design::ids::{SketchId, SpatialSketchId};

    let ir = with_configured_radius("30mm", &[0.025, 0.050, 0.025]);
    let planar = |key: &str| Some(SketchId::mint(format!("sldprt:model:sketch#{key}")).unwrap());
    let spatial = |key: &str| {
        let id = format!("sldprt:model:spatial-sketch#{key}");
        Some(SpatialSketchId::mint(id).unwrap())
    };
    let round = design::feature(&ir, "Round1").id.clone();
    let node = |role: &Role| crate::design_read::nodes::Node {
        id: round.clone(),
        name: None,
        suppressed: false,
        native_ref: String::new(),
        role: role.clone(),
        references: Vec::new(),
        repeats: None,
    };
    for (active, own, differs) in [
        (Role::Sketch(planar("a")), Role::Sketch(planar("a")), false),
        (Role::Sketch(planar("a")), Role::Sketch(planar("b")), true),
        (Role::Sketch(None), Role::Sketch(planar("b")), true),
        (Role::Sketch(planar("a")), Role::Sketch(None), true),
        (Role::Block(planar("a")), Role::Block(planar("b")), true),
        (
            Role::SpatialSketch(spatial("a")),
            Role::SpatialSketch(spatial("b")),
            true,
        ),
    ] {
        // The base nodes bind what the configuration binds, and the active
        // configuration has nodes of its own.
        let read = crate::design_read::DesignRead {
            nodes: vec![node(&own)],
            configuration_nodes: [("Default", &active), ("Large", &own)]
                .into_iter()
                .map(|(name, role)| (named(&ir, name).id.clone(), vec![node(role)]))
                .collect(),
            ..crate::design_read::DesignRead::default()
        };
        let large = format!("{} in {}", round.as_str(), named(&ir, "Large").id.as_str());
        let message = definitions(&ir, &[], &read);
        assert_eq!(
            message.is_some_and(|message| message.ends_with(&large)),
            differs,
            "{active:?} {own:?}"
        );
    }
}

#[test]
fn a_configuration_sample_without_a_design_parameter_is_named() {
    use super::super::configurations::{values::project, Configurations};
    let mut ir = with_configured_radius("30mm", &[0.025, 0.050]);
    let alternate = named(&ir, "Large").id.clone();
    let missing =
        cadmpeg_ir::design::ids::ParameterId::mint("sldprt:model:parameter#missing").unwrap();
    let mut configurations = Configurations {
        records: ir.design.configurations.clone(),
        active: ir.design.scopes[0].active_configuration.clone(),
    };
    let values = std::collections::BTreeMap::from([(missing.clone(), length(42.0))]);
    let decoded = crate::design_read::ConfigurationValues::from([(alternate.clone(), values)]);
    let samples = crate::history::configuration::ConfigurationSamples::from([(
        alternate.clone(),
        std::collections::HashSet::from([missing.clone()]),
    )]);
    let losses = project(
        &mut configurations,
        &decoded,
        &samples,
        &mut ir.design.parameters,
        Some(UnitSymbol::Mm),
    );
    assert!(losses.iter().any(|loss| loss.code
        == SldprtLossCode::DesignConfigurationParameterUnread.kind()
        && loss.message.contains(alternate.as_str())
        && loss.message.contains(missing.as_str())));
}

#[test]
fn an_unchanged_missing_parameter_does_not_charge_a_configuration_loss() {
    use super::super::configurations::{values::project, Configurations};
    let mut ir = with_configured_radius("30mm", &[0.025, 0.050]);
    let active = ir.design.scopes[0].active_configuration.clone().unwrap();
    let alternate = named(&ir, "Large").id.clone();
    let missing =
        cadmpeg_ir::design::ids::ParameterId::mint("sldprt:model:parameter#missing").unwrap();
    let mut configurations = Configurations {
        records: ir.design.configurations.clone(),
        active: Some(active.clone()),
    };
    let value = std::collections::BTreeMap::from([(missing.clone(), length(42.0))]);
    let decoded = crate::design_read::ConfigurationValues::from([
        (active, value.clone()),
        (alternate.clone(), value),
    ]);
    let samples = crate::history::configuration::ConfigurationSamples::from([(
        alternate,
        std::collections::HashSet::from([missing.clone()]),
    )]);
    let losses = project(
        &mut configurations,
        &decoded,
        &samples,
        &mut ir.design.parameters,
        Some(UnitSymbol::Mm),
    );
    assert!(!losses
        .iter()
        .any(|loss| loss.message.contains(missing.as_str())));
}

#[test]
fn an_unobserved_base_equation_does_not_get_a_computed_cache() {
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    use cadmpeg_ir::design::parameter::ParameterDefinition;
    let mut ir = with_configured_radius("10mm", &[0.010, 0.020]);
    let source = parameter_named(&ir, "D1").id.clone();
    let target = parameter_named(&ir, "D2").id.clone();
    let parameter = ir
        .design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == target)
        .unwrap();
    parameter.value = None;
    parameter.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(
        Node::Reference(ParameterRef {
            target: RefTarget::Parameter(source),
            through: None,
        }),
    )));
    let (_, losses) = project_samples(
        &mut ir,
        &[
            ("Default", &[("D1", length(10.0))]),
            ("Large", &[("D1", length(20.0))]),
        ],
    );
    assert!(losses.is_empty(), "{losses:#?}");
    assert_eq!(parameter_named(&ir, "D2").value, None);
}

#[test]
fn a_nonactive_lane_can_differ_from_the_history_attribute_without_a_conflict() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords>
        <Configuration Name="Default" SourceIndex="0"/><Configuration Name="Long" SourceIndex="1"/>
        <Extrusion Name="Boss" Type="BossExtrude" id="7" EndCondition="Blind"><Dimension Name="Depth">10mm</Dimension></Extrusion>
    </Keywords>"#));
    for (lane, code) in [0, 1].into_iter().enumerate() {
        let mut payload = resolved_feature_classes_with_ids(&[("moExtrusion_c", "Boss", 7)]);
        payload.extend_from_slice(&end_spec(code));
        payload.resize(payload.len() + 200, 0);
        source.extend(make_block(
            0x45,
            &format!("Contents/Config-{lane}-ResolvedFeatures"),
            &payload,
        ));
    }
    source.extend(active_configuration("Default"));
    let (ir, losses) = decoded(&source);
    let boss = design::feature(&ir, "Boss");
    assert!(matches!(end(&boss.definition), Limit::Amount(_)));
    let alternate = named(&ir, "Long");
    assert!(matches!(
        end(alternate.overrides.features[&boss.id]
            .definition
            .as_ref()
            .unwrap()),
        Limit::ThroughAll
    ));
    if let Some(note) = noted(
        &losses,
        SldprtLossCode::DesignConfigurationDefinitionUnstated,
    ) {
        assert!(
            !note.message.contains(alternate.id.as_str()),
            "{}",
            note.message
        );
    }
}

#[test]
fn matching_blind_end_conditions_do_not_conflict_with_the_active_two_direction_lane() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords>
        <Configuration Name="Default" SourceIndex="0"/>
        <Extrusion Name="Boss" Type="BossExtrude" id="7" EndCondition="Blind" EndCondition2="Blind"><Dimension Name="Depth">10mm</Dimension><Dimension Name="Depth2">5mm</Dimension></Extrusion>
    </Keywords>"#));
    let mut payload = resolved_feature_classes_with_ids(&[("moExtrusion_c", "Boss", 7)]);
    let mut spec = end_spec(0);
    spec[4] = 0;
    payload.extend_from_slice(&spec);
    payload.resize(payload.len() + 200, 0);
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));
    source.extend(active_configuration("Default"));
    let (ir, losses) = decoded(&source);
    let boss = design::feature(&ir, "Boss");
    let FeatureOperation::Extrude(extrude) = &boss.definition.operation else {
        panic!("extrude")
    };
    assert!(
        matches!(&extrude.span, Some(Span::Between { start, end }) if matches!(**start, Limit::Amount(_)) && matches!(**end, Limit::Amount(_)))
    );
    assert!(!losses.iter().any(|loss| loss.code
        == SldprtLossCode::DesignConfigurationDefinitionUnstated.kind()
        && loss.message.contains(boss.id.as_str())));
}
