// SPDX-License-Identifier: Apache-2.0

use super::{design_configuration, feature_input_lane};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::parameters::{ConfigurationEvaluation, ConfigurationFeatureState};
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::{
    Feature, FeatureContent, FeatureDefinition, FeatureId, FeatureOperation, FeatureSourceContent,
};
use std::collections::BTreeMap;

fn model() -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let id = FeatureId::mint("synthetic:test:id#copied-feature").unwrap();
    let dependency = FeatureId::mint("synthetic:test:id#copied-dependency").unwrap();
    let definition = FeatureDefinition::Operation(FeatureOperation::Native {
        kind: "Retained native operation".into(),
        parameters: BTreeMap::from([(
            cadmpeg_core::nonblank_literal!("Native parameter"),
            "Parameter text".into(),
        )]),
    });
    let outputs: DistinctMembers<cadmpeg_ir::ids::BodyId> =
        cadmpeg_ir::features::selections::DistinctMembers::try_from(vec![
            cadmpeg_ir::ids::BodyId::mint("synthetic:test:id#copied-body").unwrap(),
        ])
        .unwrap();
    let dependencies: DistinctMembers<FeatureId> =
        cadmpeg_ir::features::selections::DistinctMembers::try_from(vec![dependency.clone()])
            .unwrap();
    let state = ConfigurationFeatureState {
        definition: definition.clone(),
        dependencies: dependencies.clone(),
        evaluation: ConfigurationEvaluation::Active {
            outputs: outputs.clone(),
        },
    };
    ir.model.features.push(Feature {
        product_definition: None,
        id: id.clone(),
        ordinal: 0,
        name: Some("Retained feature name".into()),
        suppressed: Some(false),
        dependencies,
        source_properties: BTreeMap::from([(
            cadmpeg_core::nonblank_literal!("Source property"),
            "Property text".into(),
        )]),
        source_tag: Some("Source tag".into()),
        source_text: Some("Source text".into()),
        source_content: FeatureContent::try_from(vec![
            FeatureSourceContent::Text("Content text".into()),
            FeatureSourceContent::Feature(dependency),
        ])
        .unwrap(),
        evaluation: FeatureEvaluation::new(definition, outputs),
        native_ref: Some("Native feature reference".into()),
    });
    let mut configuration = design_configuration("copied-state", 0, Some(0), None);
    configuration.bodies = None;
    configuration.feature_states.insert(id, state);
    ir.model.configurations.push(configuration);
    ir
}

fn run_design(policy: &DecodePolicy) -> Result<(), CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy)?;
    let mut ir = model();
    let features = ir.model.features.clone();
    let configurations = crate::test_support::design_read::configurations(&ir.model);
    super::super::project_configuration_design_states(
        &ctx,
        &mut ir,
        &[],
        crate::history::configuration::ConfigurationSources {
            configurations: &configurations,
            histories: &[],
            lanes: &[feature_input_lane("lane", Some("0"))],
            pmi_dimensions: &[],
            length_unit: None,
            nodes: &crate::test_support::design_read::nodes(&features),
        },
        None,
    )?;
    assert_eq!(ir.model.features, features);
    assert!(ir.model.configurations[0].feature_states.is_empty());
    Ok(())
}

fn run_supplemental() -> Result<(), CodecError> {
    let mut ir = model();
    let expected = ir.clone();
    super::super::project_configuration_supplemental_edge_selections(
        &mut ir,
        &[feature_input_lane(
            "sldprt:feature-input:config-objects#0",
            Some("0"),
        )],
    )?;
    assert_eq!(ir, expected);
    Ok(())
}

fn run_topology() -> Result<(), CodecError> {
    let mut ir = model();
    let expected = ir.clone();
    super::super::bind_configuration_topology_selections(
        &mut ir,
        &[],
        &[feature_input_lane("lane", Some("0"))],
        &[],
        crate::history::bind::FeatureOutputSources::default(),
    )?;
    assert_eq!(ir, expected);
    Ok(())
}

fn run_sketch(policy: &DecodePolicy) -> Result<(), CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy)?;
    let mut ir = model();
    let expected = ir.clone();
    let (losses, relation_points) = super::super::project_configuration_sketch_states(
        &ctx,
        &mut ir,
        crate::history::configuration::ConfigurationSketchSources {
            read: &mut crate::design_read::DesignRead::default(),
            histories: &[],
            exact: &crate::resolved_features::profiles::ExactProfiles::default(),
        },
        &[feature_input_lane("lane", Some("0"))],
        &mut cadmpeg_ir::Annotations::default(),
        &mut crate::resolved_features::compact_reference_planes::PlaneBindings::default(),
    )?;
    assert!(losses.is_empty());
    assert_eq!(relation_points.into_notes().count(), 0);
    assert_eq!(ir, expected);
    Ok(())
}

#[test]
fn configuration_feature_copy_design_runs_under_service_policy() {
    run_design(&DecodePolicy::service()).unwrap();
}

#[test]
fn configuration_feature_copy_supplemental_runs_under_service_policy() {
    run_supplemental().unwrap();
}

#[test]
fn configuration_feature_copy_topology_runs_under_service_policy() {
    run_topology().unwrap();
}

#[test]
fn configuration_feature_copy_sketch_runs_under_service_policy() {
    run_sketch(&DecodePolicy::service()).unwrap();
}
