// SPDX-License-Identifier: Apache-2.0
//! Configuration-lane membership and inherited-state tests.

use crate::history::bind::bind_unique_sketch_feature;
use crate::history::configuration::align_configuration_parameter_kinds;
use crate::history::configuration::bind_configuration_topology_selections;
use crate::history::configuration::configuration_surface_carriers;
use crate::history::configuration::inherit_configuration_reference_plane_semantics;
use crate::history::configuration::inherit_configuration_shared_semantics;
use crate::history::configuration::project_configuration_sketch_states;
use crate::history::configuration::project_configuration_supplemental_edge_selections;
use crate::history::configuration::unresolved_configuration_lanes;
use crate::history::tests::design_configuration;
use crate::history::tests::feature;
use crate::history::tests::feature_input_lane;
use crate::history::tests::native_configuration;
use crate::history::tests::native_with_configuration_lanes;
use crate::history::tests::with_configuration_id;
use crate::history::write::configurations::sync_neutral_configurations;
use crate::records::Configuration;
use crate::records::FeatureContent;
use crate::records::FeatureHistory;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::features::parameters::DesignConfiguration;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;
use std::collections::BTreeMap;

fn native_with_configuration_id(mut configuration: Configuration, id: u32) -> Configuration {
    configuration
        .properties
        .insert(cadmpeg_core::nonblank_literal!("id"), id.to_string());
    configuration
}

#[test]
fn configuration_lane_loss_uses_stored_ids_not_partition_indices() {
    let configurations = [
        with_configuration_id(design_configuration("first", 0, Some(8), None), 1),
        with_configuration_id(design_configuration("second", 1, Some(9), None), 2),
    ];

    assert_eq!(
        unresolved_configuration_lanes(
            &configurations,
            &[
                feature_input_lane("first", Some("1")),
                feature_input_lane("second", Some("2")),
            ],
        ),
        0
    );
    assert_eq!(
        unresolved_configuration_lanes(
            &configurations,
            &[
                feature_input_lane("duplicate-first", Some("1")),
                feature_input_lane("duplicate-second", Some("1")),
                feature_input_lane("unmatched", Some("3")),
            ],
        ),
        3
    );
}

#[test]
fn unresolved_configuration_body_membership_reuses_model_surface_carriers() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#model-surface")
            .expect("identity grammar"),
        geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
        native_ref: None,
    });
    ir.model.configurations.push(DesignConfiguration {
        bodies: None,
        ..design_configuration("unresolved", 0, Some(0), None)
    });

    assert_eq!(configuration_surface_carriers(&ir, 0), ir.geometry.surfaces,);
}

#[test]
fn resolved_empty_configuration_body_membership_has_no_surface_carriers() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#model-surface")
            .expect("identity grammar"),
        geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
        native_ref: None,
    });
    ir.model
        .configurations
        .push(design_configuration("empty", 0, Some(0), None));

    assert!(configuration_surface_carriers(&ir, 0).is_empty());
}

#[test]
fn changing_shadowed_ordinal_does_not_steal_stored_id_lane() {
    let native_configurations = vec![
        native_with_configuration_id(native_configuration("explicit-native", 0, Some(7)), 1),
        native_configuration("fallback-native", 1, None),
    ];
    let mut native = native_with_configuration_lanes(
        native_configurations,
        vec![feature_input_lane("explicit-lane", Some("1"))],
    )
    .into();
    let configurations = [
        with_configuration_id(
            design_configuration("explicit", 0, Some(8), Some("explicit-native")),
            1,
        ),
        design_configuration("fallback", 2, None, Some("fallback-native")),
    ];

    sync_neutral_configurations(&configurations, &mut native).unwrap();

    assert_eq!(
        native.expect("required invariant").feature_input_lanes[0]
            .configuration
            .as_deref(),
        Some("1")
    );
}

#[test]
fn configuration_lane_index_swaps_are_simultaneous() {
    let mut native = native_with_configuration_lanes(
        vec![
            native_with_configuration_id(native_configuration("first-native", 0, None), 1),
            native_with_configuration_id(native_configuration("second-native", 1, None), 2),
        ],
        vec![
            feature_input_lane("first-lane", Some("1")),
            feature_input_lane("second-lane", Some("2")),
        ],
    )
    .into();
    let configurations = [
        with_configuration_id(
            design_configuration("first", 0, None, Some("first-native")),
            2,
        ),
        with_configuration_id(
            design_configuration("second", 1, None, Some("second-native")),
            1,
        ),
    ];

    sync_neutral_configurations(&configurations, &mut native).unwrap();

    assert_eq!(
        native
            .expect("required invariant")
            .feature_input_lanes
            .into_iter()
            .map(|lane| lane.configuration)
            .collect::<Vec<_>>(),
        [Some("2".into()), Some("1".into())]
    );
}

#[test]
fn deleting_configuration_removes_its_uniquely_owned_lane() {
    let mut native = native_with_configuration_lanes(
        vec![
            native_with_configuration_id(native_configuration("kept-native", 0, Some(9)), 1),
            native_with_configuration_id(native_configuration("deleted-native", 1, Some(10)), 2),
        ],
        vec![
            feature_input_lane("kept-lane", Some("1")),
            feature_input_lane("deleted-lane", Some("2")),
        ],
    )
    .into();

    sync_neutral_configurations(
        &[with_configuration_id(
            design_configuration("kept", 0, Some(11), Some("kept-native")),
            1,
        )],
        &mut native,
    )
    .unwrap();

    let native = native.expect("required invariant");
    assert_eq!(native.feature_input_lanes.len(), 1);
    assert_eq!(native.feature_input_lanes[0].id, "kept-lane");

    let mut native = native_with_configuration_lanes(
        vec![native_with_configuration_id(
            native_configuration("deleted-native", 0, Some(1)),
            1,
        )],
        vec![
            feature_input_lane("global-lane", None),
            feature_input_lane("deleted-lane", Some("1")),
        ],
    )
    .into();
    sync_neutral_configurations(&[], &mut native).unwrap();
    let native = native.expect("required invariant");
    assert!(native.feature_histories[0].configurations.is_empty());
    assert_eq!(native.feature_input_lanes.len(), 1);
    assert_eq!(native.feature_input_lanes[0].id, "global-lane");
}

#[test]
fn configuration_lane_follows_stored_id_or_ordinal_changes() {
    for (previous_ordinal, previous_id, previous_lane, ordinal, id, expected) in [
        (2, Some(7), "7", 3, None, "3"),
        (2, None, "2", 4, None, "4"),
    ] {
        let native_configuration =
            native_configuration("native-configuration", previous_ordinal, Some(19));
        let native_configuration = previous_id.map_or(native_configuration.clone(), |id| {
            native_with_configuration_id(native_configuration, id)
        });
        let mut native = native_with_configuration_lanes(
            vec![native_configuration],
            vec![feature_input_lane("lane", Some(previous_lane))],
        )
        .into();
        let mut configuration = design_configuration(
            "configuration",
            ordinal,
            Some(23),
            Some("native-configuration"),
        );
        if let Some(id) = id {
            configuration = with_configuration_id(configuration, id);
        }
        configuration.active = true;
        sync_neutral_configurations(&[configuration], &mut native).unwrap();

        assert_eq!(
            native.expect("required invariant").feature_input_lanes[0]
                .configuration
                .as_deref(),
            Some(expected)
        );
    }
}

#[test]
fn configuration_sketch_state_reuses_projected_neutral_sketch() {
    use cadmpeg_ir::features::parameters::{ConfigurationFeatureState, DesignConfiguration};
    use cadmpeg_ir::features::{Feature as NeutralFeature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::sketches::{
        Sketch, SketchConstraintDefinitionInput, SketchEntity, SketchEntityId, SketchGeometry,
        SketchGeometryDefinition, SketchId, SpatialSketch, SpatialSketchId,
    };

    let native_feature = feature("sketch-native", Some("7"), 0);
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![native_feature],
    };
    let feature_id = cadmpeg_ir::features::FeatureId::mint("synthetic:test:id#sketch")
        .expect("identity grammar");
    let unresolved = FeatureDefinition::Operation(FeatureOperation::Sketch {
        sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(None),
    });
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.features.push(NeutralFeature {
        product_definition: None,
        id: feature_id.clone(),
        ordinal: 0,
        name: Some("sketch-native".into()),
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            unresolved.clone(),
            cadmpeg_ir::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
        ),
        native_ref: Some("sketch-native".into()),
    });
    let spatial_feature_id = cadmpeg_ir::features::FeatureId::mint("sldprt:model:feature#spatial")
        .expect("identity grammar");
    let spatial_sketch_id = SpatialSketchId::mint("sldprt:model:spatial-sketch#spatial").unwrap();
    ir.model.features.push(NeutralFeature {
        product_definition: None,
        id: spatial_feature_id.clone(),
        ordinal: 1,
        name: Some("spatial-native".into()),
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
                sketch: Some(spatial_sketch_id.clone()),
            }),
            cadmpeg_ir::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
        ),
        native_ref: Some("spatial-native".into()),
    });
    let sketch_id = SketchId::mint("synthetic:test:id#projected-sketch").unwrap();
    ir.model.sketches.push(Sketch {
        id: sketch_id.clone(),
        name: Some("sketch-native".into()),
        configuration: Some("0".into()),
        visible: None,
        placement: cadmpeg_ir::sketches::SketchPlacement::try_resolved(
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: cadmpeg_ir::sketches::SketchProfiles::default(),
        native_ref: Some("lane".into()),
    });
    ir.model.sketch_entities.push(
        SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#configuration-line").unwrap(),
            sketch_id.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: cadmpeg_ir::math::Point2::new(0.0, 0.0),
                end: cadmpeg_ir::math::Point2::new(1.0, 0.0),
            })
            .unwrap(),
        )
        .with_native_ref(Some("line-marker".into())),
    );
    ir.model.spatial_sketches.push(SpatialSketch {
        id: spatial_sketch_id.clone(),
        name: Some("spatial-native".into()),
        configuration: Some("0".into()),
        visible: None,
        profiles: Vec::new(),
        native_ref: Some("lane".into()),
    });
    ir.model.configurations.push(DesignConfiguration {
        id: cadmpeg_ir::features::ConfigurationId::mint("synthetic:test:id#configuration")
            .expect("identity grammar"),
        ordinal: 0,
        active: true,
        source_index: Some(0),
        name: Some("Default".to_string()),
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
                    definition: unresolved,
                },
            ),
            (
                spatial_feature_id.clone(),
                ConfigurationFeatureState {
                    evaluation: cadmpeg_ir::features::parameters::ConfigurationEvaluation::Active {
                        outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
                    },
                    dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
                    definition: FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
                        sketch: None,
                    }),
                },
            ),
        ]),
        native_ref: None,
    });
    let mut lane = feature_input_lane("lane", Some("0"));
    lane.sketch_entities = vec![
        {
            let marker_id: String = "line-marker".into();
            let marker_parent: String = lane.id.clone();
            let mut constructed_marker = crate::records::SketchInputEntity::new(
                marker_id,
                marker_parent,
                0,
                10,
                crate::records::SketchInputKind::LineOrCircle,
            );
            constructed_marker.feature_ref = Some("sketch-native".into());
            constructed_marker = constructed_marker.with_test_identity(Some(1), Some(1));
            constructed_marker.state_value = None;
            constructed_marker.coordinates_m = None;
            constructed_marker.links = None;
            constructed_marker
        },
        {
            let marker_id: String = "relation-marker".into();
            let marker_parent: String = lane.id.clone();
            let mut constructed_marker = crate::records::SketchInputEntity::new(
                marker_id,
                marker_parent,
                1,
                20,
                crate::records::SketchInputKind::Relation(
                    crate::records::SketchRelationKind::Horizontal,
                ),
            );
            constructed_marker.feature_ref = Some("sketch-native".into());
            constructed_marker = constructed_marker.with_test_identity(Some(2), Some(2));
            constructed_marker.state_value = None;
            constructed_marker.coordinates_m = None;
            constructed_marker.links = crate::records::SketchInputLinks::new(
                0,
                vec![crate::records::SketchInputLink {
                    local_id: 1,
                    entity_ref: "line-marker".into(),
                }],
            );
            constructed_marker
        },
    ];

    let mut annotations = cadmpeg_ir::Annotations::default();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    project_configuration_sketch_states(
        &ctx,
        &mut ir,
        &[history],
        &[lane],
        &crate::resolved_features::profiles::ExactProfiles::default(),
        &mut annotations,
        &mut crate::resolved_features::compact_reference_planes::PlaneBindings::default(),
    )
    .unwrap();

    assert_eq!(ir.model.sketches.len(), 1);
    assert!(matches!(
        &ir.model.configurations[0].feature_states[&feature_id].definition,
        FeatureDefinition::Operation(FeatureOperation::Sketch {
            sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)),
        }) if sketch == &sketch_id
    ));
    assert!(matches!(
        &ir.model.configurations[0].feature_states[&spatial_feature_id].definition,
        FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
            sketch: Some(sketch),
        }) if sketch == &spatial_sketch_id
    ));
    assert!(ir.model.sketch_constraints.iter().any(|constraint| {
        constraint.native_ref.as_deref() == Some("relation-marker")
            && matches!(
                constraint.definition.kind(),
                SketchConstraintDefinitionInput::Horizontal { ref entity }
                    if entity.as_str() == "synthetic:test:id#configuration-line"
            )
    }));
}

#[test]
fn dissected_sketch_alias_inherits_an_omitted_class_without_solved_geometry() {
    use cadmpeg_ir::features::{Feature as NeutralFeature, FeatureDefinition, FeatureOperation};

    let mut owner = feature("owner-native", Some("63"), 0);
    owner.xml_tag = "Sketch".into();
    owner.name = "Sketch1".into();
    owner.kind = "Sketch".into();
    owner.input_class = Some("moProfileFeature_c".into());
    owner
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D1"), "10".into());
    owner.content.push(FeatureContent::Dimension("D1".into()));
    let mut alias = feature("alias-native", Some("85"), 1);
    alias.xml_tag = "Sketch".into();
    alias.name = "Sketch1<3>".into();
    alias.kind = alias.name.clone();
    alias.properties.insert(
        cadmpeg_core::nonblank_literal!("Description"),
        alias.name.clone(),
    );
    alias.parameters = owner.parameters.clone();
    alias.content = owner.content.clone();
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![owner, alias],
    };
    let neutral = |id: &str, name: &str, native_ref: &str, ordinal| NeutralFeature {
        product_definition: None,
        id: cadmpeg_ir::features::FeatureId::mint(id).expect("identity grammar"),
        ordinal,
        name: Some(name.into()),
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: Some("Sketch".into()),
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            FeatureDefinition::Operation(FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(None),
            }),
            cadmpeg_ir::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
        ),
        native_ref: Some(native_ref.into()),
    };
    let mut features = vec![
        neutral("synthetic:test:id#owner", "Sketch1", "owner-native", 0),
        neutral("synthetic:test:id#alias", "Sketch1<3>", "alias-native", 1),
    ];
    bind_unique_sketch_feature(&mut features, &[], std::slice::from_ref(&history));
    assert!(matches!(
        features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Sketch {
            sketch: cadmpeg_ir::features::SketchFeatureBinding::Unresolved
                | cadmpeg_ir::features::SketchFeatureBinding::Planar(None),
            ..
        })
    ));
    assert_eq!(
        features[1].dependencies.as_slice(),
        [features[0].id.clone()]
    );

    crate::resolved_features::component_paths::project_dissected_sketches(
        &mut features,
        &[],
        &[history],
    );
    assert!(matches!(
        features[1].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::TreeNode {
            role: cadmpeg_ir::features::tree::FeatureTreeNodeRole::DissectedProfile,
            ..
        })
    ));
}

#[test]
fn configuration_sketch_states_reuse_shared_geometry_across_lanes() {
    use cadmpeg_ir::features::parameters::{ConfigurationFeatureState, DesignConfiguration};
    use cadmpeg_ir::features::{
        Feature as NeutralFeature, FeatureDefinition, FeatureId, FeatureOperation,
    };
    use cadmpeg_ir::sketches::{SpatialSketch, SpatialSketchId};

    let feature_id = FeatureId::mint("sldprt:model:feature#spatial").expect("identity grammar");
    let sketch_id = SpatialSketchId::mint("sldprt:model:spatial-sketch#spatial").unwrap();
    let planar_state_id =
        FeatureId::mint("sldprt:model:feature#planar-state").expect("identity grammar");
    let planar_sketch_id =
        SpatialSketchId::mint("sldprt:model:spatial-sketch#planar-state").unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.features.push(NeutralFeature {
        product_definition: None,
        id: feature_id.clone(),
        ordinal: 0,
        name: Some("spatial".into()),
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
                sketch: Some(sketch_id.clone()),
            }),
            cadmpeg_ir::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
        ),
        native_ref: Some("spatial-native".into()),
    });
    ir.model.features.push(NeutralFeature {
        product_definition: None,
        id: planar_state_id.clone(),
        ordinal: 1,
        name: Some("planar-state".into()),
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
                sketch: Some(planar_sketch_id.clone()),
            }),
            cadmpeg_ir::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
        ),
        native_ref: Some("planar-state-native".into()),
    });
    ir.model.spatial_sketches.push(SpatialSketch {
        id: sketch_id.clone(),
        name: Some("spatial".into()),
        configuration: None,
        visible: None,
        profiles: Vec::new(),
        native_ref: Some("first-lane".into()),
    });
    ir.model.spatial_sketches.push(SpatialSketch {
        id: planar_sketch_id.clone(),
        name: Some("planar-state".into()),
        configuration: None,
        visible: None,
        profiles: Vec::new(),
        native_ref: Some("first-lane".into()),
    });
    for ordinal in 0..2 {
        ir.model.configurations.push(DesignConfiguration {
            id: cadmpeg_ir::features::ConfigurationId::mint(format!(
                "synthetic:test:id#configuration-{ordinal}"
            ))
            .expect("identity grammar"),
            ordinal,
            active: ordinal == 0,
            source_index: Some(ordinal),
            name: format!("Configuration {ordinal}").into(),
            material: None,
            properties: BTreeMap::new(),
            bodies: Some(cadmpeg_ir::features::selections::DistinctMembers::default()),
            parameter_values: BTreeMap::new(),
            parameter_overrides: BTreeMap::new(),
            feature_states: BTreeMap::from([
                (
                    feature_id.clone(),
                    ConfigurationFeatureState {
                        evaluation:
                            cadmpeg_ir::features::parameters::ConfigurationEvaluation::Active {
                                outputs: cadmpeg_ir::features::selections::DistinctMembers::default(
                                ),
                            },
                        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
                        definition: FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
                            sketch: None,
                        }),
                    },
                ),
                (
                    planar_state_id.clone(),
                    ConfigurationFeatureState {
                        evaluation:
                            cadmpeg_ir::features::parameters::ConfigurationEvaluation::Active {
                                outputs: cadmpeg_ir::features::selections::DistinctMembers::default(
                                ),
                            },
                        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
                        definition: FeatureDefinition::Operation(FeatureOperation::Sketch {
                            sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(None),
                        }),
                    },
                ),
            ]),
            native_ref: None,
        });
    }
    let lanes = [
        feature_input_lane("first-lane", Some("0")),
        feature_input_lane("second-lane", Some("1")),
    ];

    let mut annotations = cadmpeg_ir::Annotations::default();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    project_configuration_sketch_states(
        &ctx,
        &mut ir,
        &[],
        &lanes,
        &crate::resolved_features::profiles::ExactProfiles::default(),
        &mut annotations,
        &mut crate::resolved_features::compact_reference_planes::PlaneBindings::default(),
    )
    .unwrap();

    assert!(ir.model.configurations.iter().all(|configuration| matches!(
        &configuration.feature_states[&feature_id].definition,
        FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
            sketch: Some(projected),
        }) if projected == &sketch_id
    )));
    assert!(ir.model.configurations.iter().all(|configuration| matches!(
        &configuration.feature_states[&planar_state_id].definition,
        FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
            sketch: Some(projected),
        }) if projected == &planar_sketch_id
    )));
}

#[test]
fn configuration_sketch_state_reuses_scoped_spatial_sketch() {
    use cadmpeg_ir::features::parameters::ConfigurationFeatureState;
    use cadmpeg_ir::features::{
        Feature as NeutralFeature, FeatureDefinition, FeatureId, FeatureOperation,
    };
    use cadmpeg_ir::sketches::{SpatialSketch, SpatialSketchId};

    let feature_id =
        FeatureId::mint("sldprt:model:feature#scoped-spatial").expect("identity grammar");
    let sketch_id = SpatialSketchId::mint("sldprt:model:spatial-sketch#scoped-spatial").unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.features.push(NeutralFeature {
        product_definition: None,
        id: feature_id.clone(),
        ordinal: 0,
        name: Some("scoped-spatial".into()),
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
                sketch: Some(sketch_id.clone()),
            }),
            cadmpeg_ir::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
        ),
        native_ref: Some("scoped-spatial-native".into()),
    });
    ir.model.spatial_sketches.push(SpatialSketch {
        id: sketch_id.clone(),
        name: Some("scoped-spatial".into()),
        configuration: Some("1".into()),
        visible: None,
        profiles: Vec::new(),
        native_ref: Some("supplemental-lane".into()),
    });
    let mut configuration =
        with_configuration_id(design_configuration("configuration", 0, Some(1), None), 1);
    configuration.feature_states.insert(
        feature_id.clone(),
        ConfigurationFeatureState {
            evaluation: cadmpeg_ir::features::parameters::ConfigurationEvaluation::Active {
                outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
            },
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            definition: FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
                sketch: None,
            }),
        },
    );
    ir.model.configurations.push(configuration);

    let lanes = [feature_input_lane("resolved-lane", Some("1"))];
    let mut annotations = cadmpeg_ir::Annotations::default();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    project_configuration_sketch_states(
        &ctx,
        &mut ir,
        &[],
        &lanes,
        &crate::resolved_features::profiles::ExactProfiles::default(),
        &mut annotations,
        &mut crate::resolved_features::compact_reference_planes::PlaneBindings::default(),
    )
    .unwrap();

    assert!(matches!(
        &ir.model.configurations[0].feature_states[&feature_id].definition,
        FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
            sketch: Some(projected),
        }) if projected == &sketch_id
    ));
}

#[test]
fn supplemental_edge_paths_project_into_matching_configuration_state() {
    use cadmpeg_ir::features::edge_treatments::{ChamferGroup, ChamferSpec};
    use cadmpeg_ir::features::parameters::{ConfigurationFeatureState, DesignConfiguration};
    use cadmpeg_ir::features::selections::EdgeSelection;
    use cadmpeg_ir::features::{
        Feature as NeutralFeature, FeatureDefinition, FeatureId, FeatureOperation,
    };

    let producer_id = FeatureId::mint("synthetic:test:id#producer").expect("identity grammar");
    let consumer_id = FeatureId::mint("synthetic:test:id#consumer").expect("identity grammar");
    let unresolved = FeatureDefinition::Operation(FeatureOperation::Chamfer {
        groups: cadmpeg_ir::features::selections::NonEmptyMembers::one(ChamferGroup {
            edges: EdgeSelection::Unresolved,
            spec: ChamferSpec::Distance {
                distance: cadmpeg_ir::scalar::PositiveLength::new(1.0).unwrap(),
            },
        }),
        flip_direction: false,
    });
    let neutral_feature = |id: FeatureId, ordinal, native_ref: &str, definition| NeutralFeature {
        product_definition: None,
        id,
        ordinal,
        name: None,
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            definition,
            cadmpeg_ir::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
        ),
        native_ref: Some(native_ref.into()),
    };
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.features = vec![
        neutral_feature(
            producer_id.clone(),
            0,
            "producer-native",
            FeatureDefinition::Operation(FeatureOperation::StoredGeometry {}),
        ),
        neutral_feature(
            consumer_id.clone(),
            1,
            "consumer-native",
            unresolved.clone(),
        ),
    ];
    ir.model.configurations.push(DesignConfiguration {
        id: cadmpeg_ir::features::ConfigurationId::mint("synthetic:test:id#configuration")
            .expect("identity grammar"),
        ordinal: 0,
        active: true,
        source_index: Some(1),
        name: Some("Default".to_string()),
        material: None,
        properties: BTreeMap::from([(cadmpeg_core::nonblank_literal!("id"), "1".into())]),
        bodies: Some(cadmpeg_ir::features::selections::DistinctMembers::default()),
        parameter_values: BTreeMap::new(),
        parameter_overrides: BTreeMap::new(),
        feature_states: BTreeMap::from([
            (
                producer_id.clone(),
                ConfigurationFeatureState {
                    evaluation: cadmpeg_ir::features::parameters::ConfigurationEvaluation::Active {
                        outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
                    },
                    dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
                    definition: FeatureDefinition::Operation(FeatureOperation::StoredGeometry {}),
                },
            ),
            (
                consumer_id.clone(),
                ConfigurationFeatureState {
                    evaluation: cadmpeg_ir::features::parameters::ConfigurationEvaluation::Active {
                        outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
                    },
                    dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
                    definition: unresolved,
                },
            ),
        ]),
        native_ref: None,
    });
    let mut lane = feature_input_lane("sldprt:feature-input:config-objects#1", Some("1"));
    lane.edge_selections
        .push(crate::records::FeatureInputEdgeSelection {
            id: "selection".into(),
            parent: lane.id.clone(),
            ordinal: 0,
            offset: 100,
            object_name_ref: "name".into(),
            feature_ref: "consumer-native".into(),
            local_edge_ids: vec![7],
            components: Vec::new(),
            references: Vec::new(),
            producer_feature_refs: vec!["producer-native".into()],
            terminal_feature_ref: Some("producer-native".into()),
            mark_reference: false,
        });

    project_configuration_supplemental_edge_selections(&mut ir, &[lane]).unwrap();

    let state = &ir.model.configurations[0].feature_states[&consumer_id];
    assert_eq!(state.dependencies.as_slice(), vec![producer_id.clone()]);
    assert!(matches!(
        &state.definition,
        FeatureDefinition::Operation(FeatureOperation::Chamfer { groups, .. })
            if matches!(
                &groups[0].edges,
                EdgeSelection::Generated { edges, .. }
                    if edges.len() == 1
                        && edges[0].feature == producer_id
                        && edges[0].local_id == "7"
            )
    ));
}

#[test]
fn supplemental_edge_paths_match_projecting_every_configured_feature() {
    use cadmpeg_ir::features::edge_treatments::{ChamferGroup, ChamferSpec};
    use cadmpeg_ir::features::parameters::{ConfigurationEvaluation, ConfigurationFeatureState};
    use cadmpeg_ir::features::selections::EdgeSelection;
    use cadmpeg_ir::features::{
        Feature as NeutralFeature, FeatureDefinition, FeatureId, FeatureOperation,
    };

    let id = |name: &str| FeatureId::mint(format!("synthetic:test:id#{name}")).unwrap();
    let unresolved = FeatureDefinition::Operation(FeatureOperation::Chamfer {
        groups: cadmpeg_ir::features::selections::NonEmptyMembers::one(ChamferGroup {
            edges: EdgeSelection::Unresolved,
            spec: ChamferSpec::Distance {
                distance: cadmpeg_ir::scalar::PositiveLength::new(1.0).unwrap(),
            },
        }),
        flip_direction: false,
    });
    let neutral_feature = |name: &str, ordinal, native_ref: &str, definition| NeutralFeature {
        product_definition: None,
        id: id(name),
        ordinal,
        name: None,
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
            definition,
        ),
        native_ref: Some(native_ref.into()),
    };
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.features = vec![
        neutral_feature(
            "producer",
            0,
            "producer-native",
            FeatureDefinition::Operation(FeatureOperation::StoredGeometry {}),
        ),
        neutral_feature("consumer-a", 1, "consumer-native", unresolved.clone()),
        neutral_feature("consumer-b", 2, "consumer-native", unresolved.clone()),
        neutral_feature("second", 3, "second-native", unresolved.clone()),
        neutral_feature("unselected", 4, "unselected-native", unresolved.clone()),
    ];
    for ordinal in [1, 2] {
        let mut configuration = design_configuration(
            &format!("configuration-{ordinal}"),
            ordinal,
            Some(ordinal),
            None,
        );
        for feature in &ir.model.features {
            if ordinal == 1 && feature.id == id("consumer-b") {
                continue;
            }
            let evaluation = if ordinal == 2 && feature.id == id("second") {
                ConfigurationEvaluation::Suppressed {}
            } else {
                ConfigurationEvaluation::Active {
                    outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
                }
            };
            configuration.feature_states.insert(
                feature.id.clone(),
                ConfigurationFeatureState {
                    evaluation,
                    dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
                    definition: feature.evaluation.definition().clone(),
                },
            );
        }
        ir.model.configurations.push(configuration);
    }
    let mut lanes = Vec::new();
    for slot in ["1", "2"] {
        let mut lane = feature_input_lane(
            &format!("sldprt:feature-input:config-objects#{slot}"),
            Some(slot),
        );
        for (ordinal, (feature_ref, terminal)) in [
            ("consumer-native", "producer-native"),
            ("second-native", "consumer-native"),
        ]
        .into_iter()
        .enumerate()
        {
            lane.edge_selections
                .push(crate::records::FeatureInputEdgeSelection {
                    id: format!("selection-{ordinal}"),
                    parent: lane.id.clone(),
                    ordinal: u32::try_from(ordinal).unwrap(),
                    offset: 100,
                    object_name_ref: "name".into(),
                    feature_ref: feature_ref.into(),
                    local_edge_ids: vec![7],
                    components: Vec::new(),
                    references: Vec::new(),
                    producer_feature_refs: vec![terminal.into()],
                    terminal_feature_ref: Some(terminal.into()),
                    mark_reference: false,
                });
        }
        lanes.push(lane);
    }

    let mut expected = ir.clone();
    for (configuration_index, lane) in lanes.iter().enumerate() {
        let states = &expected.model.configurations[configuration_index].feature_states;
        let mut features = expected.model.features.clone();
        for feature in &mut features {
            if let Some(state) = states.get(&feature.id) {
                super::apply_configuration_state(feature, state);
            }
        }
        crate::resolved_features::projections::project_compact_edge_selections(
            &mut features,
            &[],
            std::slice::from_ref(lane),
        )
        .unwrap();
        let states = &mut expected.model.configurations[configuration_index].feature_states;
        for feature in features {
            if let Some(state) = states.get_mut(&feature.id) {
                state.dependencies = feature.dependencies;
                state.definition = feature.evaluation.into_parts().0;
            }
        }
    }
    project_configuration_supplemental_edge_selections(&mut ir, &lanes).unwrap();

    assert_eq!(ir, expected);
    for configuration in &ir.model.configurations {
        assert_ne!(
            configuration.feature_states[&id("second")].definition,
            unresolved
        );
        assert_eq!(
            configuration.feature_states[&id("unselected")].definition,
            unresolved
        );
    }
}

#[test]
fn configuration_offset_plane_inherits_shared_reference() {
    use cadmpeg_ir::features::datums::DatumPlaneReference;
    use cadmpeg_ir::features::selections::FaceSelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::scalar::Length;

    let base = FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
        reference: Some(DatumPlaneReference::Face {
            face: FaceSelection::Faces(vec!["test:model:face#1"
                .try_into()
                .expect("valid identity")]),
        }),
        distance: Length::new(5.0).unwrap(),
    });
    let mut configured = FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
        reference: None,
        distance: Length::new(8.0).unwrap(),
    });

    inherit_configuration_shared_semantics(&mut configured, &base).unwrap();

    let FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
        reference,
        distance,
    }) = configured
    else {
        panic!("offset-plane definition retained its variant");
    };
    assert!(reference.is_some());
    assert_eq!(distance, Length::new(8.0).unwrap());
}

#[test]
fn configuration_offset_plane_does_not_merge_a_resolved_plane_with_a_face() {
    use cadmpeg_ir::features::datums::DatumPlaneReference;
    use cadmpeg_ir::features::selections::FaceSelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::scalar::Length;

    let base = FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
        reference: Some(DatumPlaneReference::Face {
            face: FaceSelection::Faces(vec!["test:model:face#1"
                .try_into()
                .expect("valid identity")]),
        }),
        distance: Length::new(5.0).unwrap(),
    });
    let configured_origin = cadmpeg_ir::math::Point3::new(4.0, 5.0, 6.0);
    let mut configured = FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
        reference: Some(DatumPlaneReference::ResolvedPlane {
            frame: cadmpeg_ir::features::geometry::FeatureSupportPlaneFrame::new(
                configured_origin,
                cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        }),
        distance: Length::new(8.0).unwrap(),
    });

    inherit_configuration_shared_semantics(&mut configured, &base).unwrap();

    let FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
        reference: Some(DatumPlaneReference::ResolvedPlane { frame }),
        distance,
    }) = configured
    else {
        panic!("offset-plane definition retained its face reference");
    };
    assert_eq!(frame.origin(), configured_origin);
    assert_eq!(distance, Length::new(8.0).unwrap());
}

#[test]
fn scoped_offset_plane_inherits_only_a_frame_matching_reference() {
    use cadmpeg_ir::features::datums::DatumPlaneReference;
    use cadmpeg_ir::features::{
        Feature as NeutralFeature, FeatureDefinition, FeatureId, FeatureOperation,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::Length;

    let plane_id = FeatureId::mint("test:model:feature#plane").expect("identity grammar");
    let offset_id = FeatureId::mint("test:model:feature#offset").expect("identity grammar");
    let neutral_feature = |id: FeatureId, ordinal, definition| NeutralFeature {
        product_definition: None,
        id,
        ordinal,
        name: None,
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            definition,
            cadmpeg_ir::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
        ),
        native_ref: None,
    };
    let base_plane = neutral_feature(
        plane_id.clone(),
        0,
        FeatureDefinition::Operation(FeatureOperation::DatumPlane {
            frame: cadmpeg_ir::features::geometry::FeatureDatumPlaneFrame::new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, -1.0),
            )
            .unwrap(),
        }),
    );
    let base_offset = neutral_feature(
        offset_id.clone(),
        1,
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::Feature {
                feature: plane_id.clone(),
            }),
            distance: Length::new(12.0).unwrap(),
        }),
    );
    let unresolved_reference = || DatumPlaneReference::ResolvedPlane {
        frame: cadmpeg_ir::features::geometry::FeatureSupportPlaneFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
        )
        .unwrap(),
    };
    let mut configured = neutral_feature(
        offset_id.clone(),
        1,
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(unresolved_reference()),
            distance: Length::new(12.0).unwrap(),
        }),
    );

    inherit_configuration_reference_plane_semantics(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        std::slice::from_mut(&mut configured),
        &[base_plane.clone(), base_offset.clone()],
    )
    .unwrap();

    assert_eq!(configured.dependencies.as_slice(), vec![plane_id.clone()]);
    assert!(matches!(
        configured.evaluation.definition().clone(),
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::Feature { feature: reference }),
            ..
        }) if reference == plane_id
    ));

    let mut mismatched = neutral_feature(
        offset_id,
        1,
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::ResolvedPlane {
                frame: cadmpeg_ir::features::geometry::FeatureSupportPlaneFrame::new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            }),
            distance: Length::new(12.0).unwrap(),
        }),
    );
    inherit_configuration_reference_plane_semantics(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        std::slice::from_mut(&mut mismatched),
        &[base_plane, base_offset],
    )
    .unwrap();
    assert!(matches!(
        mismatched.evaluation.definition().clone(),
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::ResolvedPlane { .. }),
            ..
        })
    ));
}

#[test]
fn scoped_offset_plane_inherits_an_omitted_resolved_reference() {
    use cadmpeg_ir::features::datums::DatumPlaneReference;
    use cadmpeg_ir::features::{
        Feature as NeutralFeature, FeatureDefinition, FeatureId, FeatureOperation,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::Length;

    let plane_id = FeatureId::mint("test:model:feature#plane").expect("identity grammar");
    let offset_id = FeatureId::mint("test:model:feature#offset").expect("identity grammar");
    let neutral_feature = |id: FeatureId, definition| NeutralFeature {
        product_definition: None,
        id,
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            definition,
            cadmpeg_ir::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
        ),
        native_ref: None,
    };
    let base_plane = neutral_feature(
        plane_id.clone(),
        FeatureDefinition::Operation(FeatureOperation::DatumPlane {
            frame: cadmpeg_ir::features::geometry::FeatureDatumPlaneFrame::new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        }),
    );
    let base_offset = neutral_feature(
        offset_id.clone(),
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::Feature {
                feature: plane_id.clone(),
            }),
            distance: Length::new(6.0).unwrap(),
        }),
    );
    let mut configured = neutral_feature(
        offset_id.clone(),
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: None,
            distance: Length::new(6.0).unwrap(),
        }),
    );

    inherit_configuration_reference_plane_semantics(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        std::slice::from_mut(&mut configured),
        &[base_plane.clone(), base_offset.clone()],
    )
    .unwrap();

    assert_eq!(configured.dependencies.as_slice(), vec![plane_id]);
    assert!(matches!(
        configured.evaluation.definition().clone(),
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::Feature { feature: reference }),
            distance: actual_distance,
        }) if (reference == FeatureId::mint("test:model:feature#plane").expect("identity grammar")) && actual_distance.get() == 6.0
    ));

    let unresolved_base = neutral_feature(
        offset_id.clone(),
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::ResolvedPlane {
                frame: cadmpeg_ir::features::geometry::FeatureSupportPlaneFrame::new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            }),
            distance: Length::new(6.0).unwrap(),
        }),
    );
    let mut remains_unresolved = neutral_feature(
        offset_id,
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: None,
            distance: Length::new(6.0).unwrap(),
        }),
    );
    inherit_configuration_reference_plane_semantics(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        std::slice::from_mut(&mut remains_unresolved),
        std::slice::from_ref(&unresolved_base),
    )
    .unwrap();
    assert_eq!(
        remains_unresolved.evaluation.definition().clone(),
        unresolved_base.evaluation.definition().clone()
    );
}

#[test]
fn scoped_offset_plane_does_not_merge_a_resolved_plane_with_a_face() {
    use cadmpeg_ir::features::datums::DatumPlaneReference;
    use cadmpeg_ir::features::selections::FaceSelection;
    use cadmpeg_ir::features::{
        Feature as NeutralFeature, FeatureDefinition, FeatureId, FeatureOperation,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::Length;

    let id = FeatureId::mint("test:model:feature#face-offset").expect("identity grammar");
    let neutral_feature = |definition| NeutralFeature {
        product_definition: None,
        id: id.clone(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            definition,
            cadmpeg_ir::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
        ),
        native_ref: None,
    };
    let resolved_plane = || DatumPlaneReference::ResolvedPlane {
        frame: cadmpeg_ir::features::geometry::FeatureSupportPlaneFrame::new(
            Point3::new(2.0, 3.0, 4.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    };
    let base = neutral_feature(FeatureDefinition::Operation(
        FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::Face {
                face: FaceSelection::Faces(vec!["test:model:entity#face%231"
                    .try_into()
                    .expect("valid identity")]),
            }),
            distance: Length::new(7.0).unwrap(),
        },
    ));
    let mut configured = neutral_feature(FeatureDefinition::Operation(
        FeatureOperation::DatumOffsetPlane {
            reference: Some(resolved_plane()),
            distance: Length::new(7.0).unwrap(),
        },
    ));

    inherit_configuration_reference_plane_semantics(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        std::slice::from_mut(&mut configured),
        std::slice::from_ref(&base),
    )
    .unwrap();

    assert!(matches!(
        configured.evaluation.definition().clone(),
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::ResolvedPlane { .. }),
            ..
        })
    ));
}

#[test]
fn configuration_numeric_override_inherits_parameter_dimension() {
    use cadmpeg_ir::features::parameters::{DesignConfiguration, DesignParameter, ParameterValue};
    use cadmpeg_ir::features::{ConfigurationId, FeatureId, ParameterId};

    let mut ir = cadmpeg_ir::CadIr::empty();
    let parameter_id = ParameterId::mint("test:model:parameter#depth").expect("identity grammar");
    let count_id = ParameterId::mint("test:model:parameter#count").expect("identity grammar");
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: parameter_id.clone(),
        owner: Some(FeatureId::mint("test:model:feature#extrude").expect("identity grammar")),
        ordinal: 0,
        name: "Depth".into(),
        expression: "7mm".into(),
        display: None,
        value: Some(ParameterValue::Length(Length::new(7.0).unwrap())),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: count_id.clone(),
        owner: Some(FeatureId::mint("test:model:feature#pattern").expect("identity grammar")),
        ordinal: 0,
        name: "Count".into(),
        expression: "7".into(),
        display: None,
        value: Some(ParameterValue::Integer(7)),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    ir.model.configurations.push(DesignConfiguration {
        id: ConfigurationId::mint("test:model:configuration#default").expect("identity grammar"),
        ordinal: 0,
        active: true,
        source_index: Some(0),
        name: Some("Default".to_string()),
        material: None,
        properties: BTreeMap::new(),
        bodies: Some(cadmpeg_ir::features::selections::DistinctMembers::default()),
        parameter_values: BTreeMap::from([
            (parameter_id.clone(), ParameterValue::Integer(7)),
            (
                count_id.clone(),
                ParameterValue::Length(Length::new(0.007).unwrap()),
            ),
        ]),
        parameter_overrides: BTreeMap::new(),
        feature_states: BTreeMap::new(),
        native_ref: None,
    });

    align_configuration_parameter_kinds(&mut ir);

    assert_eq!(
        ir.model.configurations[0].parameter_values[&parameter_id],
        ParameterValue::Length(Length::new(7.0).unwrap())
    );
    assert!(!ir.model.configurations[0]
        .parameter_values
        .contains_key(&count_id));

    ir.model.configurations[0].parameter_values.insert(
        count_id.clone(),
        ParameterValue::Length(Length::new(7.0).unwrap()),
    );
    align_configuration_parameter_kinds(&mut ir);
    assert_eq!(
        ir.model.configurations[0].parameter_values[&count_id],
        ParameterValue::Integer(7)
    );

    ir.model.configurations[0].parameter_values.insert(
        count_id.clone(),
        ParameterValue::Real(cadmpeg_ir::scalar::FiniteReal::new(7.0).unwrap()),
    );
    align_configuration_parameter_kinds(&mut ir);
    assert_eq!(
        ir.model.configurations[0].parameter_values[&count_id],
        ParameterValue::Integer(7)
    );

    ir.model.configurations[0].parameter_values.insert(
        count_id.clone(),
        ParameterValue::Real(cadmpeg_ir::scalar::FiniteReal::new(7.5).unwrap()),
    );
    align_configuration_parameter_kinds(&mut ir);
    assert!(!ir.model.configurations[0]
        .parameter_values
        .contains_key(&count_id));
    for (real, expected) in [
        (
            -cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap(),
            None,
        ),
        (
            cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap(),
            Some(i64::MIN),
        ),
        (
            f64::from_bits((-cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap()).to_bits() - 1),
            Some(i64::MAX - 1023),
        ),
    ] {
        ir.model.configurations[0].parameter_values.insert(
            count_id.clone(),
            ParameterValue::Real(cadmpeg_ir::scalar::FiniteReal::new(real).unwrap()),
        );
        align_configuration_parameter_kinds(&mut ir);
        assert_eq!(
            ir.model.configurations[0].parameter_values.get(&count_id),
            expected.map(ParameterValue::Integer).as_ref()
        );
    }
}

#[test]
fn integer_parameter_refuses_real_override_outside_i64_or_fractional() {
    use cadmpeg_ir::features::parameters::{DesignParameter, ParameterValue};
    use cadmpeg_ir::features::ParameterId;
    use cadmpeg_ir::scalar::FiniteReal;

    let mut ir = cadmpeg_ir::CadIr::empty();
    let count_id = ParameterId::mint("test:model:parameter#count").expect("identity grammar");
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: count_id.clone(),
        owner: None,
        ordinal: 0,
        name: "Count".into(),
        expression: "7".into(),
        display: None,
        value: Some(ParameterValue::Integer(7)),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    ir.model
        .configurations
        .push(design_configuration("default", 0, Some(0), None));
    let below_minimum =
        f64::from_bits((cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap()).to_bits() + 1);
    assert!(below_minimum < cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap());
    for (real, expected) in [
        (below_minimum, None),
        (
            cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap(),
            Some(i64::MIN),
        ),
        (
            -cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap(),
            None,
        ),
        (-2.5, None),
        (2.5, None),
        (-2.0, Some(-2)),
    ] {
        ir.model.configurations[0].parameter_values.insert(
            count_id.clone(),
            ParameterValue::Real(FiniteReal::new(real).unwrap()),
        );
        align_configuration_parameter_kinds(&mut ir);
        assert_eq!(
            ir.model.configurations[0].parameter_values.get(&count_id),
            expected.map(ParameterValue::Integer).as_ref(),
            "real override {real:e}"
        );
    }
}

#[test]
fn configuration_topology_binding_updates_snapshot_face_selection() {
    use cadmpeg_ir::features::datums::DatumPlaneReference;
    use cadmpeg_ir::features::selections::FaceSelection;
    use cadmpeg_ir::features::{
        Feature as NeutralFeature, FeatureDefinition, FeatureId, FeatureOperation,
    };
    use cadmpeg_ir::ids::{FaceId, LoopId, ShellId, SurfaceId};
    use cadmpeg_ir::scalar::Length;
    use cadmpeg_ir::topology::{Face, Sense};

    let feature_id = FeatureId::mint("test:model:feature#offset").expect("identity grammar");
    let feature_ref = "test:history:feature#offset";
    let mut type_signature = [0_u8; 12];
    type_signature[4..8].copy_from_slice(&7_u32.to_le_bytes());
    let components = vec![crate::records::FeatureInputComponentPathEntry {
        instance: Some(0x8001),
        type_signature: type_signature.into(),
        local_id: Some(11),
    }];
    let native =
        crate::resolved_features::terminations::compact_surface_selection_value(&components);
    let selection = || crate::records::FeatureInputSurfaceSelection {
        id: "selection".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        selector: 0,
        kind: crate::records::FeatureInputSurfaceSelectionKind::Component,
        object_name_ref: String::new(),
        feature_ref: feature_ref.into(),
        producer_feature_refs: Vec::new(),
        terminal_feature_ref: None,
        components: components.clone(),
    };
    let definition = || {
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::Face {
                face: FaceSelection::Native(native.clone()),
            }),
            distance: Length::new(4.0).unwrap(),
        })
    };
    let feature = NeutralFeature {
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
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            definition(),
            cadmpeg_ir::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
        ),
        native_ref: Some(feature_ref.into()),
    };
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.features.push(feature);
    ir.geometry.faces.push(Face {
        id: FaceId::mint("test:model:entity#face").expect("identity grammar"),
        shell: ShellId::mint("test:model:entity#shell").expect("identity grammar"),
        surface: SurfaceId::mint("test:model:entity#surface").expect("identity grammar"),
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![LoopId::mint(
            "test:model:entity#loop",
        )
        .expect("identity grammar")]),
        name: None,
        color: None,
        tolerance: None,
        native_ref: None,
    });
    ir.model.configurations.push(with_configuration_id(
        design_configuration("config", 0, Some(0), None),
        1,
    ));
    ir.model.configurations[0].feature_states.insert(
        feature_id,
        cadmpeg_ir::features::parameters::ConfigurationFeatureState {
            evaluation: cadmpeg_ir::features::parameters::ConfigurationEvaluation::Active {
                outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
            },
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            definition: definition(),
        },
    );
    let mut lane = feature_input_lane("lane", Some("1"));
    lane.surface_selections.push(selection());

    bind_configuration_topology_selections(
        &mut ir,
        &[],
        &[lane],
        &[(
            cadmpeg_ir::ids::FaceId::mint("test:model:entity#face").expect("identity grammar"),
            crate::brep::PersistentFaceIdentity {
                feature_source_id: 7_u32.try_into().unwrap(),
                local_id: 11,
                trailing_fields: Vec::new(),
            },
        )],
        crate::history::bind::FeatureOutputSources::default(),
    )
    .unwrap();

    assert!(matches!(
        &ir.model.configurations[0].feature_states.values().next().unwrap().definition,
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::Face { face: FaceSelection::Resolved {
                faces,
                native: resolved_native,
            } }),
            ..
        }) if faces == &[FaceId::mint("test:model:entity#face").expect("identity grammar")] && resolved_native == &native
    ));
}

#[test]
fn configuration_frame_alias_binds_without_body_membership() {
    use cadmpeg_ir::features::datums::DatumPlaneReference;
    use cadmpeg_ir::features::selections::FaceSelection;
    use cadmpeg_ir::features::{
        Feature as NeutralFeature, FeatureDefinition, FeatureId, FeatureOperation,
    };
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{FaceId, LoopId, ShellId, SurfaceId};
    use cadmpeg_ir::scalar::Length;
    use cadmpeg_ir::topology::{Face, Sense};

    let feature_id = FeatureId::mint("test:model:feature#offset").expect("identity grammar");
    let definition = || {
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::ResolvedPlane {
                frame: cadmpeg_ir::features::geometry::FeatureSupportPlaneFrame::new(
                    Point3::new(0.0, 0.0, 5.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            }),
            distance: Length::new(4.0).unwrap(),
        })
    };
    let feature = NeutralFeature {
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
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
            definition(),
            cadmpeg_ir::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
        ),
        native_ref: None,
    };
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.features.push(feature);
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint("test:model:entity#surface").expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 5.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
        native_ref: None,
    });
    ir.geometry.faces.push(Face {
        id: FaceId::mint("test:model:entity#face").expect("identity grammar"),
        shell: ShellId::mint("test:model:entity#shell").expect("identity grammar"),
        surface: SurfaceId::mint("test:model:entity#surface").expect("identity grammar"),
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![LoopId::mint(
            "test:model:entity#loop",
        )
        .expect("identity grammar")]),
        name: None,
        color: None,
        tolerance: None,
        native_ref: None,
    });
    let mut configuration = design_configuration("config", 0, None, None);
    configuration.bodies = None;
    configuration
        .properties
        .insert(cadmpeg_core::nonblank_literal!("id"), "3".into());
    ir.model.configurations.push(configuration);
    ir.model.configurations[0].feature_states.insert(
        feature_id,
        cadmpeg_ir::features::parameters::ConfigurationFeatureState {
            evaluation: cadmpeg_ir::features::parameters::ConfigurationEvaluation::Active {
                outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
            },
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            definition: definition(),
        },
    );

    let lane = feature_input_lane("lane", Some("3"));
    bind_configuration_topology_selections(
        &mut ir,
        &[],
        &[lane],
        &[],
        crate::history::bind::FeatureOutputSources::default(),
    )
    .unwrap();

    assert!(matches!(
        &ir.model.configurations[0].feature_states.values().next().unwrap().definition,
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::Face { face: FaceSelection::Faces(faces) }),
            ..
        }) if faces == &[FaceId::mint("test:model:entity#face").expect("identity grammar")]
    ));
}

mod holes;
mod outputs;
