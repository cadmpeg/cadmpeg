// SPDX-License-Identifier: Apache-2.0
//! Feature-class, hole, plane, and profile projection tests.

use crate::classification::TreeNodeRole;
use crate::history::bind::order_model_features_for_regeneration;
use crate::history::classify::feature_tree_node_role;
use crate::history::classify::is_offset_plane;
use crate::history::classify::principal_plane_in_history;
use crate::history::configuration::restore_configuration_tree_node_definitions;
use crate::history::enrich_scene_classes;
use crate::history::parameters::native_parameter_is_length;
use crate::history::parameters::project_parameters;
use crate::history::project::neutral_feature_id;
use crate::history::project::parameter_names;
use crate::history::project::project_definition;
use crate::history::project::project_feature_content;
use crate::history::project::project_features;
use crate::history::project::projected_parameter_names;
use crate::history::project::solid::project_extrude;
use crate::history::project::solid::project_hole;
use crate::history::tests::feature;
use crate::history::tests::feature_input_lane;
use crate::records::Feature;
use crate::records::FeatureContent;
use crate::records::FeatureHistory;
use crate::records::ObjectId;
use crate::resolved_features::datums::{Datums, Plane};
use crate::resolved_features::hole_profile::{hole_sketch_construction, HoleHead, HoleTip};
use crate::test_support::datums::{frame, history, placed};
use cadmpeg_ir::features::extents::ExtrudeExtent;
use cadmpeg_ir::features::extents::ExtrudeSide;
use cadmpeg_ir::features::extents::LinearTermination;
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::profiles::ProfileRef;
use cadmpeg_ir::features::tree::FeatureTreeNodeRole;
use cadmpeg_ir::features::FeatureDefinition;
use cadmpeg_ir::features::FeatureOperation;
use cadmpeg_ir::features::FeatureSourceContent;
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::features::UnresolvedFamily;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;
use std::collections::BTreeMap;
use std::collections::HashMap;

fn with_test_ctx<T>(run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
        .expect("test decode context");
    run(&ctx)
}

#[test]
fn feature_ids_preserve_native_key_escaping() {
    for (native, expected) in [
        ("sldprt:history:feature#1:2", "sldprt:model:feature#1:2"),
        (
            "sldprt:history:feature#two#percent% space",
            "sldprt:model:feature#two%23percent%25%20space",
        ),
        ("custom-native-id", "sldprt:model:feature#custom-native-id"),
    ] {
        assert_eq!(
            neutral_feature_id(native).unwrap(),
            cadmpeg_ir::features::FeatureId::mint(expected).unwrap()
        );
    }
}

#[test]
fn configuration_dependencies_participate_in_the_shared_regeneration_order() {
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            feature("sldprt:history:feature#0:0", None, 0),
            feature("sldprt:history:feature#0:1", None, 1),
        ],
    };
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.features = project_features(
        &[history],
        &crate::resolved_features::datums::Datums::default(),
    )
    .unwrap();
    let predecessor = ir.model.features[1].id.clone();
    let consumer = ir.model.features[0].id.clone();
    ir.model
        .configurations
        .push(cadmpeg_ir::features::parameters::DesignConfiguration {
            id: cadmpeg_ir::features::ConfigurationId::mint("synthetic:test:id#configuration")
                .expect("identity grammar"),
            ordinal: 0,
            active: true,
            source_index: None,
            name: Some("configuration".to_string()),
            material: None,
            properties: BTreeMap::new(),
            parameter_overrides: BTreeMap::new(),
            bodies: None,
            parameter_values: BTreeMap::new(),
            feature_states: BTreeMap::from([(
                consumer.clone(),
                cadmpeg_ir::features::parameters::ConfigurationFeatureState {
                    evaluation: cadmpeg_ir::features::parameters::ConfigurationEvaluation::Active {
                        outputs: cadmpeg_ir::features::selections::DistinctMembers::default(),
                    },
                    dependencies: cadmpeg_ir::features::selections::DistinctMembers::try_from(
                        vec![predecessor.clone()],
                    )
                    .unwrap(),
                    definition: ir.model.features[0].evaluation.definition().clone(),
                },
            )]),
            native_ref: None,
        });

    assert!(
        with_test_ctx(|ctx| order_model_features_for_regeneration(ctx, &mut ir))
            .expect("test feature ordering")
    );
    let ordinals = ir
        .model
        .features
        .iter()
        .map(|feature| (&feature.id, feature.ordinal))
        .collect::<HashMap<_, _>>();
    assert!(ordinals[&predecessor] < ordinals[&consumer]);
    assert!(ir.model.features[0].dependencies.is_empty());
}

#[test]
fn blind_extrusion_uses_its_sole_dimension_as_depth() {
    let mut feature = feature("sldprt:history:feature#1:2", Some("12"), 2);
    feature.xml_tag = "Extrusion".into();
    feature.input_class = Some("moExtrusion_c".into());
    feature
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("s"), "2.1".into());
    feature.properties.insert(
        cadmpeg_core::nonblank_literal!("EndCondition"),
        "Blind".into(),
    );

    assert!(native_parameter_is_length(&feature, "s", Some("2.1")));
    assert!(matches!(
        project_extrude(&feature, &HashMap::new(), &HashMap::new()),
        Some(FeatureDefinition::Operation(FeatureOperation::Extrude {
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: actual_length
                    },
                    ..
                }
            },
            ..
        })) if actual_length.get() == 2.1
    ));
}

#[test]
fn modern_extrusion_with_one_source_dimension_defaults_to_blind() {
    let mut feature = feature("sldprt:history:feature#1:2", Some("12"), 2);
    feature.xml_tag = "Extrusion".into();
    feature.input_class = Some("moExtrusion_c".into());
    feature.content = vec![FeatureContent::Dimension("m".into())];
    feature
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("m"), "6.4".into());

    assert!(matches!(
        project_extrude(&feature, &HashMap::new(), &HashMap::new()),
        Some(FeatureDefinition::Operation(FeatureOperation::Extrude {
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: actual_length
                    },
                    ..
                }
            },
            ..
        })) if actual_length.get() == 6.4
    ));
}

#[test]
fn legacy_history_extrusion_keeps_depth_without_guessing_a_profile() {
    let mut profile = feature("sldprt:history:feature#1:0", Some("9"), 0);
    profile.xml_tag = "Sketch".into();
    profile.kind = "Sketch".into();
    let mut extrusion = feature("sldprt:history:feature#1:1", Some("20"), 1);
    extrusion.xml_tag = "Extrusion".into();
    extrusion.kind = "localized-boss-kind".into();
    extrusion.input_class = None;
    extrusion
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("m"), "6.8".into());
    extrusion
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("aux-1"), "1.2".into());
    extrusion
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("aux-2"), "3.4".into());
    extrusion.content = vec![
        FeatureContent::Dimension("m".into()),
        FeatureContent::Dimension("m".into()),
    ];
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![extrusion, profile],
    };

    let projected = project_features(
        &[history],
        &crate::resolved_features::datums::Datums::default(),
    )
    .unwrap();
    let extrusion = projected
        .iter()
        .find(|feature| feature.native_ref.as_deref() == Some("sldprt:history:feature#1:1"))
        .expect("legacy extrusion feature");
    let profile = projected
        .iter()
        .find(|feature| feature.native_ref.as_deref() == Some("sldprt:history:feature#1:0"))
        .expect("legacy extrusion profile");
    assert!(profile.ordinal < extrusion.ordinal);
    assert!(matches!(
        extrusion.evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            profile: ProfileRef::Planar(cadmpeg_ir::features::profiles::PlanarProfileRef::Unresolved(_)),
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind { length: actual_length },
                    ..
                }
            },
            op: BooleanOp::Join,
            ..
        }) if actual_length.get() == 6.8
    ));
}

#[test]
fn root_history_extrusion_keeps_cut_without_guessing_a_profile() {
    let mut early_profile = feature("sldprt:history:feature#1:0", Some("9"), 0);
    early_profile.xml_tag = "Sketch".into();
    early_profile.kind = "Sketch".into();

    let mut origin_profile = feature("sldprt:history:feature#1:1", Some("18"), 1);
    origin_profile.xml_tag = "Sketch".into();
    origin_profile.kind = "Sketch".into();
    origin_profile.input_class = Some("moOriginProfileFeature_c".into());

    let mut preceding_profile = feature("sldprt:history:feature#1:2", Some("19"), 2);
    preceding_profile.xml_tag = "Sketch".into();
    preceding_profile.kind = "Sketch".into();

    let mut extrusion = feature("sldprt:history:feature#1:3", Some("20"), 3);
    extrusion.xml_tag = "Extrusion".into();
    extrusion.kind = "Cut-Extrude".into();
    extrusion.input_class = Some("moICE_c".into());
    extrusion.properties.insert(
        cadmpeg_core::nonblank_literal!("DissectableRoot"),
        "true".into(),
    );
    extrusion.properties.insert(
        cadmpeg_core::nonblank_literal!("EndCondition"),
        "Blind".into(),
    );
    extrusion
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D1"), "4.2".into());
    extrusion.content = vec![FeatureContent::Dimension("D1".into())];

    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![extrusion, early_profile, origin_profile, preceding_profile],
    };

    let projected = project_features(
        &[history],
        &crate::resolved_features::datums::Datums::default(),
    )
    .unwrap();
    let extrusion = projected
        .iter()
        .find(|feature| feature.native_ref.as_deref() == Some("sldprt:history:feature#1:3"))
        .expect("root extrusion feature");
    let profile = projected
        .iter()
        .find(|feature| feature.native_ref.as_deref() == Some("sldprt:history:feature#1:2"))
        .expect("preceding extrusion profile");

    assert!(profile.ordinal < extrusion.ordinal);
    assert!(matches!(
        extrusion.evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            profile: ProfileRef::Planar(cadmpeg_ir::features::profiles::PlanarProfileRef::Unresolved(_)),
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind { length: actual_length },
                    ..
                }
            },
            op: BooleanOp::Cut,
            ..
        }) if actual_length.get() == 4.2
    ));
}

#[test]
fn repeated_dimension_content_projects_one_owned_parameter() {
    let mut feature = feature("sldprt:history:feature#1:2", None, 2);
    feature
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D1"), "2".into());
    feature.content = vec![
        FeatureContent::Dimension("D1".into()),
        FeatureContent::Dimension("D1".into()),
    ];

    assert_eq!(parameter_names(&feature), vec!["D1", "D1"]);
    assert_eq!(projected_parameter_names(&feature), vec!["D1"]);
    assert_eq!(
        (&*project_feature_content(&feature, &HashMap::new()).unwrap()),
        vec![FeatureSourceContent::Parameter(
            ParameterId::mint("sldprt:model:parameter#1:2:0").expect("identity grammar")
        )]
    );
}

#[test]
fn spatial_profile_class_projects_a_spatial_sketch() {
    let mut spatial = feature("spatial", Some("7"), 0);
    spatial.xml_tag = "Sketch".into();
    spatial.kind = "Sketch".into();
    spatial.input_class = Some("mo3DProfileFeature_c".into());

    assert_eq!(
        project_definition(
            &spatial,
            &Datums::default(),
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            std::slice::from_ref(&spatial),
        )
        .unwrap(),
        FeatureDefinition::Operation(FeatureOperation::SpatialSketch { sketch: None })
    );
}

#[test]
fn base_body_class_projects_stored_geometry_independently_of_display_name() {
    let mut base_body = feature("base-body", Some("18"), 0);
    base_body.kind = "Localized imported body".into();
    base_body.input_class = Some("moBaseBody_c".into());

    assert_eq!(
        project_definition(
            &base_body,
            &Datums::default(),
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            std::slice::from_ref(&base_body),
        )
        .unwrap(),
        FeatureDefinition::Operation(FeatureOperation::StoredGeometry {})
    );
}

#[test]
fn hole_profile_dimension_order_distinguishes_counterbore_and_thread() {
    let profile = |roles: &[(&str, &str)]| {
        let mut profile = feature("profile", Some("7"), 0);
        profile.kind = "Sketch".into();
        profile.input_class = Some("moProfileFeature_c".into());
        for (name, expression) in roles {
            profile.parameters.insert(
                cadmpeg_core::text::NonBlankString::new(*name).expect("named dimension"),
                (*expression).into(),
            );
            profile
                .content
                .push(FeatureContent::Dimension((*name).into()));
        }
        profile
    };

    let counterbore = profile(&[
        ("a", "118°"),
        ("b", "5.7"),
        ("c", "<MOD-DIAM>9"),
        ("d", "12"),
        ("e", "<MOD-DIAM>5.5"),
    ]);
    let construction = hole_sketch_construction(&counterbore).expect("required invariant");
    assert_eq!(
        construction.diameter,
        cadmpeg_ir::scalar::PositiveLength::new(5.5).unwrap()
    );
    assert_eq!(
        construction.depth,
        Some(cadmpeg_ir::scalar::PositiveLength::new(12.0).unwrap())
    );
    assert!(matches!(
        (construction.head, construction.tip),
        (
            HoleHead::Counterbore {
                diameter: actual_diameter,
                depth: actual_depth,
            },
            Some(HoleTip::Point(_)),
        ) if actual_diameter.get() == 9.0 && actual_depth.get() == 5.7
    ));

    let threaded = profile(&[
        ("a", "<MOD-DIAM>4.2"),
        ("b", "12.4"),
        ("c", "<MOD-DIAM>5"),
        ("d", "10"),
        ("e", "118°"),
    ]);
    let construction = hole_sketch_construction(&threaded).expect("required invariant");
    assert_eq!(
        construction.diameter,
        cadmpeg_ir::scalar::PositiveLength::new(4.2).unwrap()
    );
    assert_eq!(
        construction.depth,
        Some(cadmpeg_ir::scalar::PositiveLength::new(12.4).unwrap())
    );
    assert!(matches!(
        (construction.thread, construction.tip),
        (
            Some((actual_major_diameter, actual_thread_depth)),
            Some(HoleTip::Point(_)),
        ) if actual_major_diameter.get() == 5.0 && actual_thread_depth.get() == 10.0
    ));

    let tapered_thread = profile(&[
        ("a", "3.43°"),
        ("b", "6.92"),
        ("c", "118°"),
        ("d", "<MOD-DIAM>8.43"),
        ("e", "11.62"),
        ("f", "<MOD-DIAM>10.29"),
    ]);
    let construction = hole_sketch_construction(&tapered_thread).expect("tapered thread profile");
    assert_eq!(
        construction.diameter,
        cadmpeg_ir::scalar::PositiveLength::new(8.43).unwrap()
    );
    assert_eq!(
        construction.depth,
        Some(cadmpeg_ir::scalar::PositiveLength::new(11.62).unwrap())
    );
    assert!(matches!(
        (construction.thread, construction.tip),
        (
            Some((actual_major_diameter, actual_thread_depth)),
            Some(HoleTip::Point(angle)),
        ) if ((angle.get() - 118_f64.to_radians()).abs() < 1.0e-12) && actual_major_diameter.get() == 10.29 && actual_thread_depth.get() == 6.92
    ));
    assert_eq!(
        construction.tip,
        Some(HoleTip::Point(
            cadmpeg_ir::scalar::InteriorAngle::new(118_f64.to_radians()).unwrap()
        ))
    );
    assert_eq!(
        construction.taper,
        cadmpeg_ir::scalar::SlopeAngle::new(3.43_f64.to_radians() / 2.0)
    );

    let counterbore_with_exit_countersink = profile(&[
        ("a", "4.6"),
        ("b", "<MOD-DIAM>8"),
        ("c", "90°"),
        ("d", "10"),
        ("e", "<MOD-DIAM>4.5"),
        ("f", "<MOD-DIAM>4.55"),
    ]);
    let construction =
        hole_sketch_construction(&counterbore_with_exit_countersink).expect("dual-ended profile");
    assert_eq!(
        construction.diameter,
        cadmpeg_ir::scalar::PositiveLength::new(4.5).unwrap()
    );
    assert_eq!(construction.depth, None);
    assert_eq!(
        construction.head,
        HoleHead::Counterbore {
            diameter: cadmpeg_ir::scalar::PositiveLength::new(8.0).unwrap(),
            depth: cadmpeg_ir::scalar::PositiveLength::new(4.6).unwrap()
        }
    );
    assert_eq!(
        construction.exit,
        Some((
            cadmpeg_ir::scalar::PositiveLength::new(4.55).unwrap(),
            cadmpeg_ir::scalar::InteriorAngle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        ))
    );

    let counterdrill = profile(&[
        ("a", "12.4"),
        ("b", "<MOD-DIAM>5.5"),
        ("c", "118°"),
        ("d", "<MOD-DIAM>10.05"),
        ("e", "90°"),
        ("f", "5.4"),
        ("g", "<MOD-DIAM>9.95"),
    ]);
    let construction = hole_sketch_construction(&counterdrill).expect("counterdrill profile");
    assert_eq!(
        construction.diameter,
        cadmpeg_ir::scalar::PositiveLength::new(5.5).unwrap()
    );
    assert_eq!(
        construction.depth,
        Some(cadmpeg_ir::scalar::PositiveLength::new(12.4).unwrap())
    );
    assert_eq!(
        construction.head,
        HoleHead::Counterdrill {
            diameter: cadmpeg_ir::scalar::PositiveLength::new(9.95).unwrap(),
            entry_diameter: cadmpeg_ir::scalar::PositiveLength::new(10.05).unwrap(),
            depth: cadmpeg_ir::scalar::PositiveLength::new(5.4).unwrap(),
            angle: cadmpeg_ir::scalar::InteriorAngle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        }
    );
    assert_eq!(
        construction.tip,
        Some(HoleTip::Point(
            cadmpeg_ir::scalar::InteriorAngle::new(118_f64.to_radians()).unwrap()
        ))
    );

    let placement_dimensions = profile(&[
        ("a", "<MOD-DIAM>9"),
        ("b", "6"),
        ("c", "4"),
        ("d", "4"),
        ("e", "6"),
    ]);
    assert!(hole_sketch_construction(&placement_dimensions).is_none());

    let unsupported_countersink = profile(&[
        ("diameter", "<MOD-DIAM>5"),
        ("entry", "<MOD-DIAM>9"),
        ("depth", "6"),
        ("angle", "82°"),
    ]);
    assert!(hole_sketch_construction(&unsupported_countersink).is_none());

    let unsupported_counterbore = profile(&[
        ("diameter", "<MOD-DIAM>5"),
        ("entry", "<MOD-DIAM>9"),
        ("entry depth", "3"),
        ("depth", "6"),
    ]);
    assert!(hole_sketch_construction(&unsupported_counterbore).is_none());

    let mut native_profile = profile(&[("diameter", "<MOD-DIAM>6.6"), ("depth", "9.4")]);
    native_profile.id = "native-profile".into();
    native_profile.source_id = None;
    let mut native_owned = feature("native-owned-hole", None, 0);
    native_owned.properties.insert(
        cadmpeg_core::nonblank_literal!("DissectableChildren"),
        native_profile.id.clone(),
    );
    let projected = project_hole(
        &native_owned,
        &HashMap::new(),
        &[native_owned.clone(), native_profile],
    )
    .unwrap();
    assert!(matches!(
        projected, FeatureDefinition::Operation(FeatureOperation::Hole {
            shape,
            extent: Some(LinearTermination::Blind {
                length: actual_length
            }),
            ..
        }) if matches!((&shape.diameter(),), (Some(actual_diameter),) if actual_diameter.get() == 6.6 && actual_length.get() == 9.4)));

    let mut canonical = feature("hole", Some("8"), 0);
    canonical.parameters = [
        (cadmpeg_core::nonblank_literal!("Diameter"), "4.2mm".into()),
        (cadmpeg_core::nonblank_literal!("Depth"), "12.4mm".into()),
        (
            cadmpeg_core::nonblank_literal!("ThreadMajorDiameter"),
            "5mm".into(),
        ),
        (
            cadmpeg_core::nonblank_literal!("ThreadDepth"),
            "10mm".into(),
        ),
        (
            cadmpeg_core::nonblank_literal!("DrillPointAngle"),
            "118°".into(),
        ),
    ]
    .into();
    let projected = project_hole(
        &canonical,
        &HashMap::new(),
        std::slice::from_ref(&canonical),
    )
    .unwrap();
    let FeatureDefinition::Operation(FeatureOperation::Hole {
        ref shape,
        extent: Some(LinearTermination::Blind { length }),
        ..
    }) = projected
    else {
        panic!("expected canonical threaded hole: {projected:?}");
    };
    let cadmpeg_ir::features::holes::HoleConstruction::NativeThread {
        major_diameter,
        thread_depth,
        ..
    } = shape.construction()
    else {
        panic!("expected canonical threaded hole: {projected:?}");
    };
    let Some(diameter) = &shape.diameter() else {
        panic!("expected canonical threaded hole: {projected:?}");
    };
    assert!((diameter.get() - 4.2).abs() < 1.0e-12);
    assert!((major_diameter.get() - 5.0).abs() < 1.0e-12);
    assert!((thread_depth.get() - 10.0).abs() < 1.0e-12);
    assert!((length.get() - 12.4).abs() < 1.0e-12);
}

#[test]
fn scene_class_binds_only_its_explicit_source_identifier() {
    let mut first = feature("first", Some("153"), 0);
    first.kind = "localized light".into();
    let mut second = feature("second", Some("155"), 1);
    second.kind = first.kind.clone();
    let mut singleton = feature("singleton", Some("200"), 2);
    singleton.kind = "unrelated".into();
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![first, second, singleton],
    }];
    let scene = HashMap::from([(153, "moDirectionLight_c".into())]);

    enrich_scene_classes(&mut histories, &scene);

    assert_eq!(
        histories[0].features[0].input_class.as_deref(),
        Some("moDirectionLight_c")
    );
    assert_eq!(histories[0].features[1].input_class, None);
    assert_eq!(histories[0].features[2].input_class, None);
}

#[test]
fn structurally_stable_feature_manager_nodes_use_source_identity() {
    let roster = |node: &Feature| {
        let mut roster = vec![node.clone()];
        for (source, class) in [
            ("7", "moDocsFolder_c"),
            ("8", "moCommentsFolder_c"),
            ("9", "moSolidBodyFolder_c"),
            ("10", "moSurfaceBodyFolder_c"),
        ] {
            let mut sentinel = feature(
                "sentinel",
                Some(source),
                u32::try_from(roster.len()).unwrap(),
            );
            sentinel.input_class = Some(class.into());
            roster.push(sentinel);
        }
        roster
    };
    let cases = [
        ("1", TreeNodeRole::Annotations),
        ("5", TreeNodeRole::ModelOrigin),
        ("6", TreeNodeRole::LightsAndCameras),
        ("12", TreeNodeRole::AmbientLight),
        ("13", TreeNodeRole::DirectionalLight),
        ("14", TreeNodeRole::DirectionalLight),
        ("15", TreeNodeRole::DirectionalLight),
    ];

    for (source_id, expected) in cases {
        let mut node = feature("node", Some(source_id), 0);
        node.kind = "任意本地化標籤".into();
        if source_id == "5" {
            node.xml_tag = "Sketch".into();
        }
        assert_eq!(
            feature_tree_node_role(&node, &roster(&node)),
            Some(expected)
        );
    }

    let mut fourth_light = feature("fourth", Some("70"), 0);
    fourth_light.kind = "本地化方向光".into();
    let mut directional_roster = roster(&fourth_light);
    let mut first_light = feature("light", Some("13"), 13);
    first_light.kind = fourth_light.kind.clone();
    directional_roster.push(first_light);
    assert_eq!(
        feature_tree_node_role(&fourth_light, &directional_roster),
        Some(TreeNodeRole::DirectionalLight)
    );

    let mut additional_ambient = feature("additional ambient", Some("16"), 0);
    additional_ambient.kind = "本地化环境光".into();
    let mut ambient_roster = roster(&additional_ambient);
    let mut reserved_ambient = feature("ambient", Some("12"), 12);
    reserved_ambient.kind = additional_ambient.kind.clone();
    ambient_roster.push(reserved_ambient);
    assert_eq!(
        feature_tree_node_role(&additional_ambient, &ambient_roster),
        Some(TreeNodeRole::AmbientLight)
    );

    let legacy_roster = |node: &Feature| {
        let mut roster = vec![node.clone()];
        for (source, class) in [
            ("6", "moOriginProfileFeature_c"),
            ("9", "moSurfaceBodyFolder_c"),
            ("10", "moSolidBodyFolder_c"),
            ("12", "moDocsFolder_c"),
            ("13", "moCommentsFolder_c"),
        ] {
            let mut sentinel = feature(
                "sentinel",
                Some(source),
                u32::try_from(roster.len()).unwrap(),
            );
            sentinel.input_class = Some(class.into());
            roster.push(sentinel);
        }
        roster
    };
    for (source, expected) in [
        ("2", TreeNodeRole::LightsAndCameras),
        ("7", TreeNodeRole::AmbientLight),
        ("8", TreeNodeRole::DirectionalLight),
    ] {
        let node = feature("legacy", Some(source), 0);
        assert_eq!(
            feature_tree_node_role(&node, &legacy_roster(&node)),
            Some(expected)
        );
    }
    let legacy_lights = feature("legacy lights", Some("2"), 0);
    let mut complete_legacy_roster = legacy_roster(&legacy_lights);
    for (source, class) in [
        ("1", "moDetailCabinet_c"),
        ("3", "moRefPlane_c"),
        ("4", "moRefPlane_c"),
        ("5", "moRefPlane_c"),
    ] {
        let mut sentinel = feature(
            "legacy frame",
            Some(source),
            u32::try_from(complete_legacy_roster.len()).unwrap(),
        );
        sentinel.input_class = Some(class.into());
        complete_legacy_roster.push(sentinel);
    }
    for source in ["7", "8"] {
        complete_legacy_roster.push(feature(
            "legacy light",
            Some(source),
            u32::try_from(complete_legacy_roster.len()).unwrap(),
        ));
    }
    assert_eq!(
        feature_tree_node_role(&legacy_lights, &complete_legacy_roster),
        Some(TreeNodeRole::LightsAndCameras)
    );

    let roster_from = |node: &Feature, classes: &[(&str, &str)], classless_sources: &[&str]| {
        let mut features = vec![node.clone()];
        for (source, class) in classes {
            let mut sentinel = feature(
                "sentinel",
                Some(source),
                u32::try_from(features.len()).unwrap(),
            );
            sentinel.input_class = Some((*class).into());
            features.push(sentinel);
        }
        for source in classless_sources {
            features.push(feature(
                "reserved",
                Some(source),
                u32::try_from(features.len()).unwrap(),
            ));
        }
        features
    };
    let default_frame = [
        ("1", "moDetailCabinet_c"),
        ("2", "moRefPlane_c"),
        ("3", "moRefPlane_c"),
        ("4", "moRefPlane_c"),
        ("5", "moOriginProfileFeature_c"),
    ];
    let lights = feature("lights", Some("6"), 0);
    assert_eq!(
        feature_tree_node_role(&lights, &roster_from(&lights, &default_frame, &["7", "8"])),
        Some(TreeNodeRole::LightsAndCameras)
    );

    let ambient = feature("ambient", Some("10"), 0);
    let mut folders_at_seven = default_frame.to_vec();
    folders_at_seven.extend([("7", "moSolidBodyFolder_c"), ("8", "moSurfaceBodyFolder_c")]);
    assert_eq!(
        feature_tree_node_role(
            &ambient,
            &roster_from(&ambient, &folders_at_seven, &["6", "11", "12"]),
        ),
        Some(TreeNodeRole::AmbientLight)
    );

    let early_lights = feature("lights", Some("2"), 0);
    let origin_at_six = [
        ("1", "moDetailCabinet_c"),
        ("3", "moRefPlane_c"),
        ("4", "moRefPlane_c"),
        ("5", "moRefPlane_c"),
        ("6", "moOriginProfileFeature_c"),
    ];
    assert_eq!(
        feature_tree_node_role(
            &early_lights,
            &roster_from(&early_lights, &origin_at_six, &["7", "8"]),
        ),
        Some(TreeNodeRole::LightsAndCameras)
    );

    let ambiguous = feature("node", Some("99"), 0);
    assert_eq!(feature_tree_node_role(&ambiguous, &[]), None);

    let mut exploded_views = ambiguous.clone();
    exploded_views.name.clear();
    assert_eq!(
        feature_tree_node_role(&exploded_views, &roster(&exploded_views)),
        Some(TreeNodeRole::ExplodedViews)
    );

    let mut reference_plane = feature("node", Some("5"), 0);
    reference_plane.input_class = Some("moRefPlane_c".into());
    assert_eq!(feature_tree_node_role(&reference_plane, &[]), None);

    let mut sheet_metal = feature("node", Some("-1"), 0);
    sheet_metal.name.clear();
    assert_eq!(
        feature_tree_node_role(&sheet_metal, &roster(&sheet_metal)),
        Some(TreeNodeRole::SheetMetal)
    );
    sheet_metal.name = "任意本地化鈑金根節點".into();
    assert_eq!(
        feature_tree_node_role(&sheet_metal, &roster(&sheet_metal)),
        Some(TreeNodeRole::SheetMetal)
    );
    assert_eq!(feature_tree_node_role(&sheet_metal, &[]), None);
}

#[test]
fn sketch_block_instances_bind_to_adjacent_typed_definition_objects() {
    let mut instance = feature("instance", Some("25"), 1);
    instance.input_class = Some("moSketchBlockInst_c".into());
    let mut compact_instance = feature("compact instance", Some("34"), 2);
    compact_instance.input_class = Some("moSketchBlockInst_c".into());
    let mut definition = feature("definition", Some("23"), 0);
    definition.input_class = Some("moSketchBlockDef_c".into());
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![definition, instance, compact_instance],
    }];
    let mut lane = feature_input_lane("lane", None);
    lane.native_payload.resize(500, 0);
    let write_local_id = |payload: &mut [u8], offset: usize, token: [u8; 4], local_id: u16| {
        payload[offset..offset + 4].copy_from_slice(&[0xff; 4]);
        payload[offset + 4..offset + 8].copy_from_slice(&token);
        payload[offset + 12..offset + 18].copy_from_slice(&[0x02, 0, 0, 0, 0, 0]);
        payload[offset + 18..offset + 20].copy_from_slice(&local_id.to_le_bytes());
        payload[offset + 40..offset + 44].copy_from_slice(&[0, 0, 1, 0]);
    };
    write_local_id(&mut lane.native_payload, 180, [0x11, 0x22, 0x33, 0x01], 0);
    write_local_id(
        &mut lane.native_payload,
        250,
        [0x11, 0x22, 0x33, 0x01],
        0x0115,
    );
    lane.native_payload[294..296].copy_from_slice(&[0x26, 0x81]);
    for (index, value) in [0.00575_f64, -0.169, 0.0].into_iter().enumerate() {
        let start = 296 + index * 8;
        lane.native_payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    lane.native_payload[388..390].copy_from_slice(&0x0115_u16.to_le_bytes());
    write_local_id(
        &mut lane.native_payload,
        420,
        [0x44, 0x55, 0x66, 0x01],
        0x0115,
    );
    lane.native_payload[464..466].copy_from_slice(&[0x73, 0x81]);
    for (index, value) in [0.01075_f64, -0.132, 0.0].into_iter().enumerate() {
        let start = 466 + index * 8;
        lane.native_payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    lane.names = vec![
        crate::records::FeatureInputName {
            id: "instance-name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 100,
            object_id: ObjectId::from_value(25),
            value: "instance".into(),
        },
        crate::records::FeatureInputName {
            id: "definition-name".into(),
            parent: "lane".into(),
            ordinal: 1,
            offset: 140,
            object_id: ObjectId::from_value(23),
            value: "definition".into(),
        },
        crate::records::FeatureInputName {
            id: "compact-instance-name".into(),
            parent: "lane".into(),
            ordinal: 2,
            offset: 340,
            object_id: ObjectId::from_value(34),
            value: "compact".into(),
        },
    ];

    crate::resolved_features::reference_geometry::enrich_history_sketch_block_references(
        &mut histories,
        &[lane],
        &[],
    );

    assert_eq!(
        histories[0].features[1]
            .properties
            .get("BlockDefinition")
            .map(String::as_str),
        Some("23")
    );
    assert_eq!(
        histories[0].features[1]
            .properties
            .get("BlockOrigin")
            .map(String::as_str),
        Some("5.75mm,-169mm,0mm")
    );
    assert_eq!(
        histories[0].features[2]
            .properties
            .get("BlockOrigin")
            .map(String::as_str),
        Some("10.75mm,-132mm,0mm")
    );
    assert_eq!(
        histories[0].features[2]
            .properties
            .get("BlockDefinition")
            .map(String::as_str),
        Some("23")
    );
}

/// A sketch-block instance record: the marker at offset 8 follows the object
/// identifier, and the 256 bytes from the marker hold the fixed fields.
fn block_instance_payload(source: u32, flag: u32, padding: u32, rows: [f64; 9]) -> Vec<u8> {
    let marker = 8;
    let mut payload = vec![0; marker + 256];
    payload[marker - 4..marker].copy_from_slice(&source.to_le_bytes());
    payload[marker..marker + 5].copy_from_slice(&[0xff, 0xff, 0x1f, 0x00, 0x03]);
    payload[marker + 48..marker + 56].copy_from_slice(&1.0_f64.to_le_bytes());
    for (index, value) in rows.into_iter().enumerate() {
        let start = marker + 64 + index * 8;
        payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[marker + 136..marker + 140].copy_from_slice(&flag.to_le_bytes());
    payload[marker + 140..marker + 144].copy_from_slice(&padding.to_le_bytes());
    for (index, value) in [0.25_f64, -0.5, 0.0].into_iter().enumerate() {
        let start = marker + 144 + index * 8;
        payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[marker + 168..marker + 176].copy_from_slice(&1.0_f64.to_le_bytes());
    payload
}

fn block_instance_history(source: &str) -> Vec<FeatureHistory> {
    let mut instance = feature("instance", Some(source), 0);
    instance.input_class = Some("moSketchBlockInst_c".into());
    vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![instance],
    }]
}

#[test]
fn sketch_block_placement_reads_the_record_of_a_supplemental_lane_with_any_padding() {
    const QUARTER_TURN: [f64; 9] = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let main = feature_input_lane("lane", None);
    let mut supplemental = feature_input_lane("lane#config-objects", None);
    supplemental.native_payload = block_instance_payload(25, 0, 0x1234_5678, QUARTER_TURN).into();

    let mut histories = block_instance_history("25");
    crate::resolved_features::reference_geometry::enrich_history_sketch_block_references(
        &mut histories,
        std::slice::from_ref(&main),
        std::slice::from_ref(&supplemental),
    );
    let properties = &histories[0].features[0].properties;
    assert_eq!(
        properties.get("BlockAxes").map(String::as_str),
        Some("0,1,0,-1,0,0,0,0,1")
    );
    assert_eq!(
        properties.get("BlockOrigin").map(String::as_str),
        Some("250mm,-500mm,0mm")
    );
    assert_eq!(properties.get("BlockScale").map(String::as_str), Some("1"));

    let mut histories = block_instance_history("25");
    crate::resolved_features::reference_geometry::enrich_history_sketch_block_references(
        &mut histories,
        std::slice::from_ref(&main),
        &[],
    );
    assert!(!histories[0].features[0]
        .properties
        .contains_key("BlockOrigin"));
}

#[test]
fn sketch_block_placement_refuses_an_identity_flag_the_rows_contradict() {
    const QUARTER_TURN: [f64; 9] = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    const IDENTITY: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let main = feature_input_lane("lane", None);
    for (flag, rows, resolved) in [
        (1, QUARTER_TURN, false),
        (2, QUARTER_TURN, false),
        (2, IDENTITY, false),
        (1, IDENTITY, true),
        (0, QUARTER_TURN, true),
    ] {
        let mut lane = feature_input_lane("lane#config-objects", None);
        lane.native_payload = block_instance_payload(25, flag, 0, rows).into();
        let mut histories = block_instance_history("25");
        crate::resolved_features::reference_geometry::enrich_history_sketch_block_references(
            &mut histories,
            std::slice::from_ref(&main),
            std::slice::from_ref(&lane),
        );
        assert_eq!(
            histories[0].features[0]
                .properties
                .contains_key("BlockOrigin"),
            resolved
        );
    }
}

#[test]
fn principal_plane_requires_the_reference_plane_native_class() {
    let mut plane = feature("plane", Some("2"), 0);
    assert_eq!(crate::classification::principal_plane(&plane), None);
    plane.input_class = Some("moRefPlane_c".into());
    assert_eq!(
        crate::classification::principal_plane(&plane),
        Some(cadmpeg_ir::features::PrincipalPlane::Front)
    );
}

#[test]
fn shifted_reserved_triplet_does_not_classify_principal_planes() {
    let mut scene = feature("scene", Some("2"), 0);
    let mut front = feature("front", Some("3"), 1);
    let mut top = feature("top", Some("4"), 2);
    let mut right = feature("right", Some("5"), 3);
    for plane in [&mut front, &mut top, &mut right] {
        plane.input_class = Some("moRefPlane_c".into());
    }
    scene.input_class = Some("moSceneFolder_c".into());
    let features = [scene, front.clone(), top.clone(), right.clone()];
    let by_source = features
        .iter()
        .filter_map(|feature| Some((feature.source_id?, feature)))
        .collect::<HashMap<_, _>>();

    assert_eq!(
        principal_plane_in_history(&front, &by_source, &features),
        None
    );
    assert_eq!(
        principal_plane_in_history(&top, &by_source, &features),
        None
    );
    assert_eq!(
        principal_plane_in_history(&right, &by_source, &features),
        None
    );
}

#[test]
fn angular_plane_parameter_does_not_claim_offset_semantics() {
    let mut plane = feature("plane", Some("90"), 0);
    plane.input_class = Some("moRefPlane_c".into());
    plane
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D1"), "0rad".into());
    let datums = placed(
        &[history(vec![plane.clone()])],
        [(
            "plane",
            Plane {
                frame: Some(frame([0.0, 70.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0])),
                ..Plane::default()
            },
        )],
    );

    assert!(!is_offset_plane(&plane));
    assert_eq!(
        project_definition(
            &plane,
            &datums,
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            std::slice::from_ref(&plane),
        )
        .unwrap(),
        FeatureDefinition::Operation(FeatureOperation::DatumPlane {
            frame: cadmpeg_ir::features::geometry::FeatureDatumPlaneFrame::new(
                Point3::new(0.0, 70.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(-1.0, 0.0, 0.0)
            )
            .unwrap(),
        })
    );
}

#[test]
fn length_plane_parameter_claims_offset_semantics() {
    let mut plane = feature("plane", Some("90"), 0);
    plane.input_class = Some("moRefPlane_c".into());
    plane
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D1"), "70mm".into());

    assert!(is_offset_plane(&plane));
    assert_eq!(
        project_definition(
            &plane,
            &placed(&[history(vec![plane.clone()])], []),
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            std::slice::from_ref(&plane),
        )
        .unwrap(),
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: None,
            distance: Length::new(70.0).unwrap(),
        })
    );
}

#[test]
fn frameless_reference_plane_remains_typed_unresolved() {
    let mut plane = feature("plane", Some("90"), 0);
    plane.input_class = Some("moRefPlane_c".into());

    assert_eq!(
        project_definition(
            &plane,
            &Datums::default(),
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            std::slice::from_ref(&plane),
        )
        .unwrap(),
        FeatureDefinition::Operation(FeatureOperation::Unresolved {
            family: UnresolvedFamily::DatumPlane
        })
    );
}

#[test]
fn legacy_principal_plane_requires_a_complete_matching_triplet() {
    let front = feature("front", Some("2"), 0);
    let top = feature("top", Some("3"), 1);
    let right = feature("right", Some("4"), 2);
    let features = [&front, &top, &right]
        .into_iter()
        .map(|feature| (feature.source_id.expect("required invariant"), feature))
        .collect::<HashMap<_, _>>();
    assert_eq!(
        principal_plane_in_history(&front, &features, &[]),
        Some(cadmpeg_ir::features::PrincipalPlane::Front)
    );

    let mut mismatched = right.clone();
    mismatched.kind = "Different".into();
    let features = [&front, &top, &mismatched]
        .into_iter()
        .map(|feature| (feature.source_id.expect("required invariant"), feature))
        .collect::<HashMap<_, _>>();
    assert_eq!(principal_plane_in_history(&front, &features, &[]), None);
}

#[test]
fn idless_legacy_principal_planes_require_an_exact_bounded_triplet() {
    let front = feature("front", None, 10);
    let top = feature("top", None, 11);
    let right = feature("right", None, 12);
    let mut successor = feature("origin", None, 13);
    successor.kind = "Other".into();
    let records = [front.clone(), top.clone(), right.clone(), successor.clone()];

    assert_eq!(
        principal_plane_in_history(&front, &HashMap::new(), &records),
        Some(cadmpeg_ir::features::PrincipalPlane::Front)
    );

    let mut unbounded = records.clone();
    unbounded[3].kind = unbounded[0].kind.clone();
    assert_eq!(
        principal_plane_in_history(&front, &HashMap::new(), &unbounded),
        None
    );

    let second_front = feature("front-2", None, 20);
    let second_top = feature("top-2", None, 21);
    let second_right = feature("right-2", None, 22);
    let mut second_successor = feature("origin-2", None, 23);
    second_successor.kind = "Other".into();
    let ambiguous = [
        front,
        top,
        right,
        successor,
        second_front,
        second_top,
        second_right,
        second_successor,
    ];
    assert_eq!(
        principal_plane_in_history(&ambiguous[0], &HashMap::new(), &ambiguous),
        None
    );
}

#[test]
fn native_attribute_records_are_metadata_not_model_features() {
    let mut definition = feature("definition", Some("-1"), 0);
    definition.name = "VendorSettings.1".into();
    definition.parameters.insert(
        cadmpeg_core::nonblank_literal!("VendorSettings.1"),
        "0".into(),
    );
    let mut attribute = feature("attribute", Some("27"), 1);
    attribute.name = "VendorSettings.14236".into();
    attribute.input_class = Some("moAttribute_c".into());
    let mut comments = feature("comments", Some("28"), 2);
    comments.input_class = Some("moConfigCommentsFolder_c".into());
    let mut alignment = feature("alignment", Some("29"), 3);
    alignment.input_class = Some("moAlignGroup_c".into());
    let mut model = feature("model", Some("30"), 4);
    model.xml_tag = "Sketch".into();
    model.kind = "Sketch".into();
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![definition, attribute, comments, alignment, model],
    };

    let projected = project_features(
        std::slice::from_ref(&history),
        &crate::resolved_features::datums::Datums::default(),
    )
    .unwrap();
    assert_eq!(projected.len(), 1);
    assert_eq!(projected[0].native_ref.as_deref(), Some("model"));
    assert!(project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &[history]
    )
    .unwrap()
    .is_empty());
}

#[test]
fn native_attribute_definition_type_is_metadata_without_an_instance_name_match() {
    let mut definition = feature("definition", Some("-1"), 0);
    definition.kind = "Attribute-Definition".into();
    definition.name = "NativeAttributeFamily".into();
    definition.parameters.insert(
        cadmpeg_core::nonblank_literal!("NativeAttributeFamily"),
        "0".into(),
    );
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![definition],
    };

    assert!(project_features(
        std::slice::from_ref(&history),
        &crate::resolved_features::datums::Datums::default()
    )
    .unwrap()
    .is_empty());
    assert!(project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &[history]
    )
    .unwrap()
    .is_empty());
}

#[test]
fn configuration_snapshots_preserve_base_tree_node_roles() {
    let light = feature("light", Some("30"), 0);
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![light],
    };
    let mut configured = project_features(
        std::slice::from_ref(&history),
        &crate::resolved_features::datums::Datums::default(),
    )
    .unwrap();
    assert!(matches!(
        configured[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Native { .. })
    ));
    let mut base = configured.clone();
    base[0]
        .evaluation
        .set_definition(FeatureDefinition::Operation(FeatureOperation::TreeNode {
            role: FeatureTreeNodeRole::DirectionalLight,
            children: cadmpeg_ir::features::tree::TreeChildren::default(),
        }));

    restore_configuration_tree_node_definitions(&mut configured, &base);
    assert!(matches!(
        configured[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::TreeNode {
            role: FeatureTreeNodeRole::DirectionalLight,
            ..
        })
    ));
}

#[test]
fn hole_profile_rejects_more_than_supported_dimension_roles() {
    let mut profile = feature("profile", Some("7"), 0);
    for (name, expression) in [
        ("a", "<MOD-DIAM>5"),
        ("b", "1"),
        ("c", "2"),
        ("d", "3"),
        ("e", "4"),
        ("f", "5"),
        ("g", "6"),
        ("h", "7"),
    ] {
        profile.parameters.insert(
            cadmpeg_core::text::NonBlankString::new(name).expect("named dimension"),
            expression.into(),
        );
        profile.content.push(FeatureContent::Dimension(name.into()));
    }
    assert!(hole_sketch_construction(&profile).is_none());
}

#[test]
fn hole_profile_parameter_fallback_requires_no_dimension_content() {
    let mut profile = feature("profile", Some("7"), 0);
    profile.parameters.insert(
        cadmpeg_core::nonblank_literal!("diameter"),
        "<MOD-DIAM>5".into(),
    );
    profile
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("depth"), "9".into());
    let construction = hole_sketch_construction(&profile).expect("fallback hole dimensions");
    assert_eq!(construction.diameter.get(), 5.0);
    assert_eq!(
        construction
            .depth
            .map(cadmpeg_ir::scalar::PositiveLength::get),
        Some(9.0)
    );
    profile
        .content
        .push(FeatureContent::Dimension("missing".into()));
    assert!(hole_sketch_construction(&profile).is_none());
}

#[test]
fn extrusion_profile_does_not_follow_source_identifier_order() {
    let mut older = feature("sketch-one", Some("11"), 0);
    older.xml_tag = "Sketch".into();
    older.kind = "Sketch".into();
    older.input_class = Some("moProfileFeature_c".into());
    let mut newer = older.clone();
    newer.id = "sketch-two".into();
    newer.source_id = crate::records::FeatureSource::from_value(37);
    let candidates = [older, newer];
    let sources = candidates
        .iter()
        .map(|candidate| (candidate.source_id.unwrap(), candidate))
        .collect::<HashMap<_, _>>();
    let names = HashMap::from([
        ("11".to_owned(), "sketch-one"),
        ("37".to_owned(), "sketch-two"),
    ]);
    for root in [false, true] {
        let mut extrusion = feature("extrusion", Some("64"), 2);
        extrusion.xml_tag = "Extrusion".into();
        extrusion.kind = "Extrusion".into();
        extrusion.content = vec![FeatureContent::Dimension("D1".into())];
        extrusion
            .parameters
            .insert(cadmpeg_core::nonblank_literal!("D1"), "12mm".into());
        if root {
            extrusion.input_class = Some("moICE_c".into());
            extrusion.properties.insert(
                cadmpeg_core::nonblank_literal!("DissectableRoot"),
                "true".into(),
            );
        }
        let projected = project_definition(
            &extrusion,
            &Datums::default(),
            &HashMap::new(),
            &names,
            &sources,
            &candidates,
        )
        .unwrap();
        assert!(matches!(
            projected,
            FeatureDefinition::Operation(FeatureOperation::Extrude {
                profile: ProfileRef::Planar(
                    cadmpeg_ir::features::profiles::PlanarProfileRef::Unresolved(_)
                ),
                ..
            })
        ));
        extrusion
            .properties
            .insert(cadmpeg_core::nonblank_literal!("Profile"), "11".into());
        let projected = project_definition(
            &extrusion,
            &Datums::default(),
            &HashMap::new(),
            &names,
            &sources,
            &candidates,
        )
        .unwrap();
        assert!(
            matches!(projected, FeatureDefinition::Operation(FeatureOperation::Extrude { profile: ProfileRef::Planar(cadmpeg_ir::features::profiles::PlanarProfileRef::Native(ref native)), .. }) if native == "sketch-one")
        );
    }
}
