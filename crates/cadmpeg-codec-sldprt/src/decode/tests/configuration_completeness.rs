// SPDX-License-Identifier: Apache-2.0
//! Configuration snapshot design-completeness tests.

use crate::decode::complete_resolved_configuration_parameter_snapshots;
use crate::decode::snapshot_active_configuration;
use crate::decode::sync_active_configuration_resolutions;
use cadmpeg_ir::features::extents::LinearTermination;
use cadmpeg_ir::features::holes::{HoleBottom, HoleKind, HolePlacement};
use cadmpeg_ir::features::parameters::{
    ConfigurationFeatureState, DesignConfiguration, DesignParameter, ParameterValue,
};
use cadmpeg_ir::features::patterns::{PatternKind, PatternSeed, PatternTransform};
use cadmpeg_ir::features::tree::FeatureTreeNodeRole;
use cadmpeg_ir::features::{
    ConfigurationId, Feature, FeatureDefinition, FeatureId, FeatureOperation, ParameterId,
};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::CadIr;
use std::collections::BTreeMap;

#[test]
fn active_configuration_inherits_late_feature_resolutions() {
    let mut ir = CadIr::empty();
    let feature_id = FeatureId::mint("synthetic:test:id#mirror").expect("identity grammar");
    let seed =
        PatternSeed::Feature(FeatureId::mint("synthetic:test:id#seed").expect("identity grammar"));
    ir.model.features.push(Feature {
        product_definition: None,
        id: feature_id.clone(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Pattern {
                seeds: vec![seed.clone()],
                pattern: PatternKind::new(PatternTransform::Mirror {
                    plane_origin: cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(
                        1.0, 2.0, 3.0,
                    ))
                    .unwrap(),
                    plane_normal: cadmpeg_ir::features::geometry::FeatureDirection3::new(
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .unwrap(),
                })
                .unwrap(),
            }),
        ),
        native_ref: None,
    });
    let hole_id = FeatureId::mint("synthetic:test:id#hole").expect("identity grammar");
    ir.model.features.push(Feature {
        product_definition: None,
        id: hole_id.clone(),
        ordinal: 1,
        name: None,
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Hole {
                profile: None,
                profile_filter: None,
                face: None,
                direction: None,
                placements: Some(vec![HolePlacement::Axis {
                    origin: cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(
                        1.0, 2.0, 3.0,
                    ))
                    .unwrap(),
                    axis: cadmpeg_ir::features::geometry::FeatureDirection3::new(Vector3::new(
                        0.0, 0.0, 1.0,
                    ))
                    .unwrap(),
                }]),
                shape: cadmpeg_ir::features::holes::HoleShape::new(
                    cadmpeg_ir::features::holes::HoleConstruction::form(HoleKind::Simple),
                    None,
                    Some(cadmpeg_ir::scalar::PositiveLength::new(4.0).unwrap()),
                )
                .unwrap(),
                extent: Some(LinearTermination::Blind {
                    length: cadmpeg_ir::scalar::NonZeroLength::new(12.0).unwrap(),
                }),
                bottom: Some(HoleBottom::Flat),
                taper_angle: None,
                allow_multi_profile_faces: None,
            }),
        ),
        native_ref: None,
    });
    ir.model.configurations.push(DesignConfiguration {
        id: ConfigurationId::mint("synthetic:test:id#configuration").expect("identity grammar"),
        ordinal: 0,
        active: true,
        source_index: Some(0),
        name: Some("Configuration".to_string()),
        material: None,
        properties: BTreeMap::new(),
        bodies: Some(cadmpeg_ir::features::selections::DistinctMembers::default()),
        parameter_values: BTreeMap::new(),
        parameter_overrides: BTreeMap::new(),
        feature_states: BTreeMap::from([
            (
                feature_id.clone(),
                ConfigurationFeatureState {
                    evaluation: cadmpeg_ir::features::parameters::ConfigurationEvaluation::Active {
                        outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
                    },
                    dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
                    definition: FeatureDefinition::Operation(FeatureOperation::Pattern {
                        seeds: vec![seed],
                        pattern: PatternKind::UNRESOLVED,
                    }),
                },
            ),
            (
                hole_id.clone(),
                ConfigurationFeatureState {
                    evaluation: cadmpeg_ir::features::parameters::ConfigurationEvaluation::Active {
                        outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
                    },
                    dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
                    definition: FeatureDefinition::Operation(FeatureOperation::Hole {
                        profile: None,
                        profile_filter: None,
                        face: None,
                        direction: None,
                        placements: None,
                        shape: cadmpeg_ir::features::holes::HoleShape::new(
                            cadmpeg_ir::features::holes::HoleConstruction::form(HoleKind::Simple),
                            None,
                            None,
                        )
                        .unwrap(),
                        extent: None,
                        bottom: None,
                        taper_angle: None,
                        allow_multi_profile_faces: None,
                    }),
                },
            ),
        ]),
        native_ref: None,
    });

    sync_active_configuration_resolutions(&mut ir).unwrap();

    assert!(
        matches!(&(ir.model.configurations[0].feature_states[&feature_id].definition),
            FeatureDefinition::Operation(FeatureOperation::Pattern {
                pattern: admitted_pattern,
                ..
            }) if matches!(admitted_pattern.definition(), PatternTransform::Mirror { .. })
        )
    );
    assert!(matches!(
    &ir.model.configurations[0].feature_states[&hole_id].definition, FeatureDefinition::Operation(FeatureOperation::Hole {
        placements,
        shape,
        extent: Some(LinearTermination::Blind {
            length: actual_length
        }),
        bottom: Some(HoleBottom::Flat),
        ..
    }) if matches!(
        (&shape.diameter(),),
        (Some(actual_diameter),)
            if (placements.as_ref().is_some_and(|placements| placements.len() == 1))
            && actual_diameter.get() == 4.0
            && actual_length.get() == 12.0
    )));

    let FeatureDefinition::Operation(FeatureOperation::Hole {
        placements,
        shape,
        extent,
        bottom,
        ..
    }) = &mut ir.model.configurations[0]
        .feature_states
        .get_mut(&hole_id)
        .expect("hole state")
        .definition
    else {
        unreachable!();
    };
    let mut edited_diameter = shape.diameter();
    let diameter = &mut edited_diameter;
    *placements = None;
    *diameter = Some(cadmpeg_ir::scalar::PositiveLength::new(8.0).unwrap());
    *extent = Some(LinearTermination::ThroughAll {});
    *bottom = None;

    *shape = cadmpeg_ir::features::holes::HoleShape::new(
        shape.construction().clone(),
        *shape.exit_kind(),
        edited_diameter,
    )
    .unwrap();
    sync_active_configuration_resolutions(&mut ir).unwrap();
    assert!(matches!(
    &ir.model.configurations[0].feature_states[&hole_id].definition, FeatureDefinition::Operation(FeatureOperation::Hole {
        placements,
        shape,
        extent: Some(LinearTermination::ThroughAll {}),
        bottom: None,
        ..
    }) if matches!(
        (&shape.diameter(),),
        (Some(actual_diameter),)
            if (placements.as_ref().is_some_and(|placements| placements.len() == 1))
            && actual_diameter.get() == 8.0
    )));
}

#[test]
fn active_configuration_snapshots_final_neutral_design_state() {
    let mut ir = CadIr::empty();
    let feature_id = FeatureId::mint("synthetic:test:id#feature").expect("identity grammar");
    ir.model.features.push(Feature {
        product_definition: None,
        id: feature_id.clone(),
        ordinal: 0,
        name: None,
        suppressed: Some(true),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::try_from(vec![
            FeatureId::mint("synthetic:test:id#dependency").expect("identity grammar"),
        ])
        .unwrap(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            FeatureDefinition::Operation(FeatureOperation::TreeNode {
                role: FeatureTreeNodeRole::History,
                children: cadmpeg_ir::features::tree::TreeChildren::default(),
            }),
            cadmpeg_ir::features::selections::DistinctMembers::try_from(vec![BodyId::mint(
                "test:model:entity#body",
            )
            .expect("identity grammar")])
            .unwrap(),
        ),
        native_ref: None,
    });
    let parameter_id = ParameterId::mint("synthetic:test:id#parameter").expect("identity grammar");
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: parameter_id.clone(),
        owner: Some(feature_id.clone()),
        ordinal: 0,
        name: "D1".into(),
        expression: "12mm".into(),
        value: Some(ParameterValue::Length(Length::new(12.0).unwrap())),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        display: None,
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    for (ordinal, active) in [(0, true), (1, false)] {
        ir.model.configurations.push(DesignConfiguration {
            id: ConfigurationId::mint(format!("synthetic:test:id#configuration-{ordinal}"))
                .expect("identity grammar"),
            ordinal,
            active,
            source_index: Some(ordinal),
            name: format!("Configuration {ordinal}").into(),
            material: None,
            properties: BTreeMap::new(),
            bodies: Some(cadmpeg_ir::features::selections::DistinctMembers::default()),
            parameter_values: BTreeMap::new(),
            parameter_overrides: BTreeMap::new(),
            feature_states: BTreeMap::new(),
            native_ref: None,
        });
    }

    snapshot_active_configuration(&mut ir);

    assert_eq!(
        ir.model.configurations[0].parameter_values[&parameter_id],
        ParameterValue::Length(Length::new(12.0).unwrap())
    );
    assert_eq!(
        ir.model.configurations[0].feature_states[&feature_id],
        ConfigurationFeatureState {
            evaluation: cadmpeg_ir::features::parameters::ConfigurationEvaluation::Suppressed {},
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::try_from(vec![
                FeatureId::mint("synthetic:test:id#dependency").expect("identity grammar")
            ],)
            .unwrap(),
            definition: FeatureDefinition::Operation(FeatureOperation::TreeNode {
                role: FeatureTreeNodeRole::History,
                children: cadmpeg_ir::features::tree::TreeChildren::default(),
            }),
        }
    );
    assert!(ir.model.configurations[1].parameter_values.is_empty());
    assert!(ir.model.configurations[1].feature_states.is_empty());

    ir.model.configurations[0].parameter_values.insert(
        parameter_id.clone(),
        ParameterValue::Length(Length::new(25.0).unwrap()),
    );
    ir.model.configurations[0]
        .feature_states
        .get_mut(&feature_id)
        .expect("active feature state")
        .evaluation = cadmpeg_ir::features::parameters::ConfigurationEvaluation::Active {
        outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
    };
    snapshot_active_configuration(&mut ir);
    assert_eq!(
        ir.model.configurations[0].parameter_values[&parameter_id],
        ParameterValue::Length(Length::new(25.0).unwrap())
    );
    assert!(!ir.model.configurations[0].feature_states[&feature_id]
        .evaluation
        .is_suppressed());
}

#[test]
fn resolved_configuration_snapshots_inherit_only_independent_parameter_values() {
    use crate::design_read::parameters::{Parameter, ParameterValue};

    let mut read = crate::design_read::DesignRead::default();
    let independent = ParameterId::mint("synthetic:test:id#independent").expect("identity grammar");
    let overridden = ParameterId::mint("synthetic:test:id#overridden").expect("identity grammar");
    let dependent = ParameterId::mint("synthetic:test:id#dependent").expect("identity grammar");
    let parameter = |id: ParameterId, value, dependencies: Vec<ParameterId>| Parameter {
        id,
        owner: None,
        ordinal: 0,
        name: "D1".into(),
        expression: "12mm".into(),
        value: Some(value),
        dependencies,
        display: None,
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    };
    read.parameters = vec![
        parameter(
            independent.clone(),
            ParameterValue::Length(Length::new(12.0).unwrap()),
            Vec::new(),
        ),
        parameter(
            overridden.clone(),
            ParameterValue::Length(Length::new(20.0).unwrap()),
            Vec::new(),
        ),
        parameter(
            dependent.clone(),
            ParameterValue::Length(Length::new(24.0).unwrap()),
            vec![independent.clone()],
        ),
    ];
    let configuration =
        ConfigurationId::mint("synthetic:test:id#resolved").expect("identity grammar");
    read.values.insert(
        configuration.clone(),
        BTreeMap::from([(
            overridden.clone(),
            ParameterValue::Length(Length::new(25.0).unwrap()),
        )]),
    );

    complete_resolved_configuration_parameter_snapshots(&mut read);

    assert_eq!(
        read.values[&configuration],
        BTreeMap::from([
            (
                independent,
                ParameterValue::Length(Length::new(12.0).unwrap())
            ),
            (
                overridden,
                ParameterValue::Length(Length::new(25.0).unwrap())
            ),
        ])
    );
    assert!(!read.values[&configuration].contains_key(&dependent));
    assert_eq!(read.values.len(), 1);
}
