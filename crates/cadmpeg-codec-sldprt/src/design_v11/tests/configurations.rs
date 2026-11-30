// SPDX-License-Identifier: Apache-2.0
//! The design configurations of a part (§5.11) and what a CADIR write of
//! them keeps.

use super::*;
use crate::design_read::parameters::ParameterValue as Stored;

use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides};
use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};
use cadmpeg_ir::features::parameters::DesignConfiguration as ModelConfiguration;

use crate::test_support::cadir::round_trip;
use crate::test_support::history::resolved_features_payload_with_names_relation_and_scalar;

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
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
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
    for configuration in &ir.model.configurations {
        assert!(message.contains(configuration.id.as_str()), "{message}");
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
    assert!((value.get() - 50.0).abs() < 1e-9);
    assert_eq!(
        *unit,
        Unit(vec![UnitFactor {
            symbol: UnitSymbol::Mm,
            power: std::num::NonZeroI8::new(1).unwrap(),
        }])
    );
    let Some(ParameterValue::Number(cached)) = &literal.value else {
        panic!("a number: {literal:#?}");
    };
    assert!((cached.get() - 50.0).abs() < 1e-9);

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

fn parameter_named<'a>(ir: &'a CadIr, name: &str) -> &'a DesignParameter {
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
}

fn stored<'a>(ir: &'a CadIr, name: &str) -> &'a ModelConfiguration {
    ir.model
        .configurations
        .iter()
        .find(|configuration| configuration.name.as_deref() == Some(name))
        .unwrap()
}

/// `Twin` stores the active configuration's radius, which differs from the
/// history's text at the literal's digits, and states no override; `Large`
/// stores another radius and states one.
#[test]
fn a_configuration_storing_the_active_configurations_values_states_no_override() {
    let active = 0.012_345_666_666_666_7;
    let ir = with_configured_radius("12.34567mm", &[active, 0.05, active]);
    let radius = parameter_named(&ir, "D1");
    assert!(stored(&ir, "Twin")
        .parameter_values
        .contains_key(&radius.id));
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
        crate::design_v11::parameters::number_node(value, Some(UnitSymbol::Mm)).unwrap(),
    ))
}

fn project_samples(
    ir: &mut CadIr,
    values: &[(&str, &[(&str, Stored)])],
) -> (
    DesignConfiguration,
    bool,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    use super::super::configurations::{values::project, Configurations};

    let mut read = crate::design_read::ConfigurationValues::new();
    let mut samples = crate::history::configuration::ConfigurationSamples::new();
    for &(configuration, values) in values {
        let parameters = values
            .iter()
            .map(|(name, value)| (parameter_named(ir, name).id.clone(), value.clone()))
            .collect::<std::collections::BTreeMap<_, _>>();
        let lane = ir
            .model
            .configurations
            .iter()
            .find(|lane| lane.name.as_deref() == Some(configuration))
            .unwrap();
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
    let (cuts, losses) = project(
        &mut configurations,
        &read,
        &samples,
        &mut ir.design.parameters,
        Some(UnitSymbol::Mm),
    );
    let alternate = configurations
        .records
        .into_iter()
        .find(|record| record.name.as_ref().is_some_and(|name| name == "Large"))
        .unwrap();
    let cut = cuts.contains(&alternate.id);
    (alternate, cut, losses)
}

#[test]
fn a_stored_result_overrides_the_expression_evaluated_with_the_alternate_inputs() {
    for (driving, result) in [(25.0, 70.0), (50.0, 50.0), (50.0, 70.0)] {
        let mut ir = with_configured_radius("30mm", &[0.025, 0.025]);
        let (large, cut, losses) = project_samples(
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
        assert!(!cut);
        assert!(losses.is_empty(), "{losses:#?}");
    }
}

#[test]
fn an_incompatible_value_repeats_the_base_when_the_inherited_result_agrees() {
    for (driving, reading, unread) in [(25.0, 50, false), (25.0, 70, true), (50.0, 50, true)] {
        let mut ir = with_configured_radius("25mm", &[0.025, 0.025]);
        let (large, cut, losses) = project_samples(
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
        assert_eq!(cut, unread, "{driving}, {reading}");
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
    c.id = cadmpeg_ir::ParameterId::mint("sldprt:model:parameter#dependent-C").unwrap();
    c.name = Some(cadmpeg_core::nonblank_literal!("C"));
    let step = crate::design_v11::parameters::number_node(1.0, Some(UnitSymbol::Mm)).unwrap();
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
    let (large, cut, losses) = project_samples(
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
    assert_eq!(large.overrides.parameters.len(), 1);
    assert!(large
        .overrides
        .parameters
        .contains_key(&parameter_named(&ir, "D1").id));
    assert!(!cut);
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
    let (large, cut, losses) = project_samples(&mut ir, &[("Large", &[("D2", length(70.0))])]);
    let entry = &large.overrides.parameters[&id];
    assert_eq!(entry.expression, None);
    assert_eq!(entry.value, Some(number(70.0)));
    assert!(!cut);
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
    let values = super::read_of(&ir).values;
    let active = &values[&stored(&ir, "Default").id];
    let alternate = &values[&stored(&ir, "Large").id];
    assert_eq!(active[d1], length(25.0));
    assert_eq!(alternate[d1], length(25.0));
    assert_eq!(alternate[d2], length(70.0));
    assert!(!named(&ir, "Large").overrides.parameters.contains_key(d1));
}

/// Each configuration that is not active is named for its unread
/// suppression.
#[test]
fn configurations_that_are_not_active_name_their_unread_suppression() {
    let ir = with_configured_radius("30mm", &[0.025, 0.050, 0.025]);
    let configurations = crate::design_v11::configurations::Configurations {
        records: ir.design.configurations.clone(),
        active: Some(named(&ir, "Default").id.clone()),
    };
    let round = feature_named(&ir, "Round1");
    let note = crate::design_v11::configurations::unread_states(
        &configurations,
        std::slice::from_ref(round),
    )
    .unwrap();
    assert_eq!(
        note.code,
        SldprtLossCode::DesignConfigurationSuppressionUnread.kind()
    );
    let (large, twin) = (&named(&ir, "Large").id, &named(&ir, "Twin").id);
    assert!(
        note.message.starts_with("2 configurations")
            && note
                .message
                .ends_with(&format!("{}, {}", large.as_str(), twin.as_str())),
        "{note:#?}"
    );
}

/// A configuration states the definition that its lane states otherwise than
/// the active one's, and is named where the decoder does not read all of it
/// or the base does not state what the active one's lane states.
#[test]
fn a_configuration_states_the_definition_that_its_lane_states() {
    use cadmpeg_ir::design::feature::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::topology::Unstated;

    let ir = with_configured_radius("30mm", &[0.025, 0.050, 0.025]);
    let round = feature_named(&ir, "Round1").clone();
    let base = Feature {
        unstated: None,
        definition: FeatureDefinition {
            operation: crate::design_v11::operation::origin(),
            ..round.definition.clone()
        },
        ..round
    };
    let other = Feature {
        definition: FeatureDefinition {
            operation: FeatureOperation::Datum(Box::new(cadmpeg_ir::design::ops::datum::Datum {
                element: cadmpeg_ir::design::ops::datum::DatumElement::Points(Vec::new()),
                link: None,
                native_options: cadmpeg_ir::design::options::NativeOptions::new(),
                source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
            })),
            ..base.definition.clone()
        },
        ..base.clone()
    };
    let unread = Feature {
        unstated: Some(Unstated::Members),
        ..other.clone()
    };
    let project = |active: &Feature, own: &Feature| {
        let mut configurations = crate::design_v11::configurations::Configurations {
            records: ir.design.configurations.clone(),
            active: Some(named(&ir, "Default").id.clone()),
        };
        for record in &mut configurations.records {
            record.overrides = Overrides::default();
        }
        let stated = [("Default", active), ("Large", own), ("Twin", active)]
            .map(|(name, feature)| (named(&ir, name).id.clone(), vec![feature.clone()]));
        let note = crate::design_v11::configurations::definitions::project(
            &mut configurations,
            &mut [base.clone()],
            &stated,
            &crate::design_read::DesignRead::default(),
        );
        let overrides = configurations
            .records
            .into_iter()
            .flat_map(|record| {
                let id = record.id;
                let features = record.overrides.features.into_values();
                features.map(move |state| (id.clone(), state.definition))
            })
            .collect::<Vec<_>>();
        (overrides, note.map(|note| note.message))
    };
    let large = &named(&ir, "Large").id;
    assert_eq!(
        project(&base, &other),
        (vec![(large.clone(), Some(other.definition.clone()))], None)
    );
    assert_eq!(project(&base, &base), (Vec::new(), None));
    assert_eq!(project(&other, &other), (Vec::new(), None));
    for (active, own) in [(&base, &unread), (&other, &base_moved(&base))] {
        let (overrides, message) = project(active, own);
        assert!(overrides.is_empty(), "{overrides:#?}");
        let message = message.unwrap();
        assert!(
            message.starts_with("1 features")
                && message.ends_with(&format!("{} in {}", base.id.as_str(), large.as_str())),
            "{message}"
        );
    }
}

/// `feature` with an operation that neither it nor its configurations state.
fn base_moved(feature: &Feature) -> Feature {
    let mut moved = feature.clone();
    moved.definition.refine = Some(true);
    moved
}

/// A configuration is restated without its custom properties, and one other
/// than the active one without the feature suppressions that differ from the
/// active one's and that its overrides do not state. Configurations whose
/// positions follow their ordinals keep the ordinals.
#[test]
fn a_configuration_is_restated_without_what_its_record_does_not_state() {
    use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides};
    use cadmpeg_ir::design::projection::restated::Restater;
    use cadmpeg_ir::features::parameters::{
        ConfigurationEvaluation, ConfigurationFeatureState, DesignConfiguration as Model,
    };
    use cadmpeg_ir::features::{ConfigurationId, FeatureDefinition, FeatureId, FeatureOperation};
    use std::collections::{BTreeMap, BTreeSet};

    let id =
        |key: &str| ConfigurationId::mint(format!("sldprt:model:configuration#{key}")).unwrap();
    let boss = FeatureId::mint("sldprt:model:feature#boss").unwrap();
    let state = |evaluation| ConfigurationFeatureState {
        evaluation,
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        definition: FeatureDefinition::Operation(FeatureOperation::StoredGeometry {}),
    };
    let model = |key: &str, ordinal, evaluation, properties: &[(&str, &str)]| Model {
        id: id(key),
        ordinal,
        active: ordinal == 0,
        source_index: Some(ordinal),
        name: Some(key.to_owned()),
        material: None,
        properties: properties
            .iter()
            .map(|(name, value)| {
                (
                    cadmpeg_core::text::NonBlankString::new(*name).unwrap(),
                    (*value).to_owned(),
                )
            })
            .collect(),
        parameter_overrides: BTreeMap::new(),
        bodies: None,
        parameter_values: BTreeMap::new(),
        feature_states: BTreeMap::from([(boss.clone(), state(evaluation))]),
        native_ref: None,
    };
    let design = |key: &str| DesignConfiguration {
        id: id(key),
        scope: cadmpeg_ir::ids::ProductDefinitionId::mint(ROOT).unwrap(),
        name: cadmpeg_core::text::NonBlankString::new(key.to_owned()),
        position: None,
        parent: None,
        comment: None,
        overrides: Overrides::default(),
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        native_ref: Some(key.to_owned()),
        unstated: None,
    };
    let mut ir = CadIr::empty();
    ir.model.configurations = vec![
        model(
            "default",
            0,
            ConfigurationEvaluation::Active {
                outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
            },
            &[],
        ),
        model(
            "short",
            1,
            ConfigurationEvaluation::Suppressed {},
            &[("PartNo", "2")],
        ),
    ];
    let configurations = super::super::configurations::Configurations {
        records: vec![design("default"), design("short")],
        active: Some(id("default")),
    };
    super::super::configurations::restate(
        &mut ir,
        &configurations,
        &[],
        &[],
        &std::collections::HashSet::new(),
    );
    let default = ir.model.restated().get(id("default").as_str()).unwrap();
    let active = Restater::Record(id("default").as_str().to_owned());
    assert_eq!(
        default.cut_by(|restater| restater == &active),
        Some(BTreeSet::from(["ordinal"]))
    );
    let short = ir.model.restated().get(id("short").as_str()).unwrap();
    let by = Restater::Record(id("short").as_str().to_owned());
    assert_eq!(
        short.cut_by(|restater| restater == &by).map(Vec::from_iter),
        Some(vec!["feature_states", "ordinal", "properties"])
    );

    let other = FeatureId::mint("sldprt:model:feature#other").unwrap();
    ir.model.configurations[1].properties.clear();
    ir.model.configurations[1].feature_states = BTreeMap::from([(
        boss.clone(),
        ConfigurationFeatureState {
            evaluation: ConfigurationEvaluation::Active {
                outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
            },
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::try_from(vec![other])
                .unwrap(),
            definition: FeatureDefinition::Operation(FeatureOperation::Unresolved {
                family: cadmpeg_ir::features::UnresolvedFamily::DatumPlane,
            }),
        },
    )]);
    ir.model.configurations[0].feature_states = BTreeMap::from([(
        boss.clone(),
        state(ConfigurationEvaluation::Active {
            outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
        }),
    )]);
    *ir.model.restated_mut() = cadmpeg_ir::design::projection::restated::Restatements::default();
    super::super::configurations::restate(
        &mut ir,
        &configurations,
        &[],
        &[],
        &std::collections::HashSet::new(),
    );
    let short = ir.model.restated().get(id("short").as_str()).unwrap();
    assert_eq!(
        short.cut_by(|restater| restater == &by).map(Vec::from_iter),
        Some(vec![
            "feature_states.definition",
            "feature_states.dependencies",
            "ordinal"
        ])
    );

    let mut configurations = configurations;
    for (record, position) in configurations.records.iter_mut().zip(0..) {
        record.position = Some(position);
    }
    *ir.model.restated_mut() = cadmpeg_ir::design::projection::restated::Restatements::default();
    super::super::configurations::restate(
        &mut ir,
        &configurations,
        &[],
        &[],
        &std::collections::HashSet::new(),
    );
    let default = ir.model.restated().get(id("default").as_str()).unwrap();
    assert_eq!(
        default.cut_by(|restater| restater == &active),
        Some(BTreeSet::new())
    );
}
