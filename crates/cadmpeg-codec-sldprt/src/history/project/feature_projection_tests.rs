// SPDX-License-Identifier: Apache-2.0
//! Native history identity and classification tests.

use crate::classification::TreeNodeRole;
use crate::history::classify::{feature_tree_node_role, scene_role_is_assumed, PrincipalPlanes};
use crate::history::project::neutral_feature_id;
use crate::history::tests::{feature, feature_input_lane};
use crate::history::WalkedClasses;
use crate::history::{enrich_design_classes, enrich_scene_classes, DesignClasses};
use crate::records::{Feature, FeatureContent, FeatureHistory, ObjectId};
use crate::resolved_features::hole_profile::hole_sketch_construction;
use crate::resolved_features::stream_votes::StreamVotes;
use crate::test_support::name_record;
use std::collections::{BTreeMap, HashMap};

fn by_number(by_object: HashMap<u32, String>) -> WalkedClasses {
    WalkedClasses {
        by_object,
        shared: HashMap::new(),
    }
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
            cadmpeg_ir::design::ids::FeatureId::mint(expected).unwrap()
        );
    }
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
fn design_classes_bind_by_object_and_then_by_a_classed_sibling() {
    let record = |ordinal: u32, source: &str, kind: &str, class: Option<&str>| {
        let mut record = feature(kind, Some(source), ordinal);
        record.kind = kind.into();
        record.input_class = class.map(str::to_owned);
        record
    };
    let mut fillet = record(3, "13", "Fillet", None);
    fillet
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D1"), "2".into());
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            record(0, "10", "Bound", Some("moExtrusion_c")),
            record(1, "11", "Walked", None),
            record(2, "12", "Fillet", None),
            fillet,
            record(4, "14", "Mixed", Some("moFlatPattern_c")),
            record(5, "15", "Mixed", Some("moTemplateFlatPattern_c")),
            record(6, "16", "Mixed", None),
        ],
    }];
    let classes = |entries: &[(u32, &str)]| {
        entries
            .iter()
            .map(|(source, class)| (*source, (*class).to_owned()))
            .collect::<HashMap<_, _>>()
    };
    let mut design = DesignClasses {
        scene: HashMap::new(),
        walked: by_number(classes(&[(10, "moRefPlane_c"), (11, "moMacroFeature_c")])),
        configured: HashMap::new(),
        ..DesignClasses::default()
    };
    assert!(design.leave_unclassed(&histories));
    design.configured = classes(&[(11, "moRefAxis_c"), (12, "Fillet_c")]);

    enrich_design_classes(&mut histories, &design);

    let bound = histories[0]
        .features
        .iter()
        .map(|feature| feature.input_class.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(
        bound,
        [
            Some("moExtrusion_c"),
            Some("moMacroFeature_c"),
            Some("Fillet_c"),
            Some("Fillet_c"),
            Some("moFlatPattern_c"),
            Some("moTemplateFlatPattern_c"),
            None,
        ]
    );
}

#[test]
fn a_walked_extrusion_class_replaces_a_bound_one() {
    let record = |ordinal: u32, source: &str, class: &str| {
        let mut record = feature("boss", Some(source), ordinal);
        record.input_class = Some(class.into());
        record
    };
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            record(0, "10", "moBossThin_c"),
            record(1, "11", "moBossThin_c"),
            record(2, "12", "moBossThin_c"),
        ],
    }];
    let walked = [(10, "moICE_c"), (11, "moRefPlane_c")];
    let walked = walked.map(|(source, class)| (source, class.to_owned()));
    let design = DesignClasses {
        scene: HashMap::new(),
        walked: by_number(HashMap::from(walked)),
        configured: HashMap::new(),
        ..DesignClasses::default()
    };
    enrich_design_classes(&mut histories, &design);
    let features = histories[0].features.iter();
    let bound = features.map(|feature| feature.input_class.as_deref().unwrap());
    assert_eq!(
        bound.collect::<Vec<_>>(),
        ["moICE_c", "moBossThin_c", "moBossThin_c"]
    );
}

#[test]
fn a_configured_class_goes_before_the_class_of_a_sibling() {
    let record = |ordinal: u32, source: &str| {
        let mut record = feature("cut", Some(source), ordinal);
        record.kind = "BossExtrude".into();
        record
    };
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![record(0, "10"), record(1, "11")],
    }];
    let mut design = DesignClasses {
        scene: HashMap::new(),
        walked: by_number(HashMap::from([(10, "moCut_c".to_owned())])),
        configured: HashMap::new(),
        ..DesignClasses::default()
    };
    assert!(design.leave_unclassed(&histories));
    design.configured = HashMap::from([(11, "moExtrusion_c".to_owned())]);

    enrich_design_classes(&mut histories, &design);

    assert_eq!(
        histories[0].features[0].input_class.as_deref(),
        Some("moCut_c")
    );
    assert_eq!(
        histories[0].features[1].input_class.as_deref(),
        Some("moExtrusion_c")
    );
}
#[test]
fn a_walked_sketch_class_corrects_the_bound_one() {
    let record = |ordinal: u32, source: &str, class: &str| {
        let mut record = feature("sketch", Some(source), ordinal);
        record.input_class = Some(class.into());
        record
    };
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            record(0, "10", "mo3DProfileFeature_c"),
            record(1, "11", "moProfileFeature_c"),
            record(2, "12", "moProfileFeature_c"),
        ],
    }];
    let design = DesignClasses {
        scene: HashMap::new(),
        walked: by_number(HashMap::from([
            (10, "moProfileFeature_c".to_owned()),
            (11, "mo3DProfileFeature_c".to_owned()),
            (12, "moExtrusion_c".to_owned()),
        ])),
        configured: HashMap::new(),
        ..DesignClasses::default()
    };

    enrich_design_classes(&mut histories, &design);

    let classes = histories[0].features.iter();
    assert_eq!(
        classes
            .map(|feature| feature.input_class.as_deref().unwrap())
            .collect::<Vec<_>>(),
        [
            "moProfileFeature_c",
            "mo3DProfileFeature_c",
            "moProfileFeature_c"
        ]
    );
}
#[test]
fn a_shared_object_classes_its_feature_and_a_detail_folder_its_token() {
    let record = |ordinal: u32, tag: &str, source: &str, kind: &str| {
        let mut record = feature("node", Some(source), ordinal);
        record.xml_tag = tag.into();
        record.kind = kind.into();
        record
    };
    let mut cut = record(4, "Feature", "13", "Cut");
    cut.input_class = Some("moCut_c".into());
    let mut cut_profile = record(5, "Sketch", "13", "Profile");
    cut_profile.input_class = Some("moCut_c".into());
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            record(0, "Feature", "10", "Boss"),
            record(1, "Sketch", "10", "Profile"),
            record(2, "Sketch", "11", "Profile"),
            record(3, "Feature", "12", "Detail Folder"),
            cut,
            cut_profile,
        ],
    }];
    let design = DesignClasses {
        scene: HashMap::new(),
        walked: by_number(HashMap::from([
            (10, "moExtrusion_c".to_owned()),
            (11, "moProfileFeature_c".to_owned()),
        ])),
        configured: HashMap::new(),
        ..DesignClasses::default()
    };

    enrich_design_classes(&mut histories, &design);

    let classes = histories[0]
        .features
        .iter()
        .map(|feature| feature.input_class.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(
        classes,
        [
            Some("moExtrusion_c"),
            Some("moProfileFeature_c"),
            Some("moProfileFeature_c"),
            Some("moDetailFolder_c"),
            Some("moCut_c"),
            Some("moProfileFeature_c"),
        ]
    );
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

    let mut body_folders = origin_at_six.to_vec();
    body_folders.extend([
        ("9", "moSurfaceBodyFolder_c"),
        ("10", "moSolidBodyFolder_c"),
    ]);
    let mut views = feature("node", Some("654"), 0);
    views.name.clear();
    let mut sheet_root = feature("node", Some("-1"), 0);
    sheet_root.name.clear();
    let role = |node: &Feature, roster: &[(&str, &str)]| {
        feature_tree_node_role(node, &roster_from(node, roster, &[]))
    };
    assert_eq!(
        role(&early_lights, &body_folders),
        Some(TreeNodeRole::LightsAndCameras)
    );
    assert_eq!(role(&early_lights, &origin_at_six), None);
    for roster in [&body_folders[..], &origin_at_six, &[]] {
        assert_eq!(role(&views, roster), Some(TreeNodeRole::ExplodedViews));
        assert_eq!(role(&sheet_root, roster), Some(TreeNodeRole::SheetMetal));
    }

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

    let mut missing_origin = lane.clone();
    missing_origin.native_payload[250..320].fill(0);
    let mut conflicting = histories.clone();
    crate::resolved_features::reference_geometry::enrich_history_sketch_block_references(
        &mut conflicting,
        &[lane.clone(), missing_origin],
        &[],
        &mut StreamVotes::default(),
    );
    assert!(!conflicting[0].features[1]
        .properties
        .contains_key("BlockOrigin"));
    assert!(conflicting[0].features[2]
        .properties
        .contains_key("BlockOrigin"));

    crate::resolved_features::reference_geometry::enrich_history_sketch_block_references(
        &mut histories,
        &[lane],
        &[],
        &mut StreamVotes::default(),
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

fn indexed_definitions(indices: [u16; 2], cut: usize) -> [Option<String>; 2] {
    let instance = "moSketchBlockInst_c";
    let definition = "moSketchBlockDef_c";
    let objects = [
        (25, instance, 0xffff),
        (650, definition, 0),
        (26, instance, 0xffff),
        (700, definition, 0),
        (27, instance, indices[0]),
        (28, instance, indices[1]),
    ];
    let mut lane = feature_input_lane("lane", None);
    let mut payload = Vec::new();
    let mut features = Vec::new();
    for (ordinal, (source, class, word)) in (0_u32..).zip(objects) {
        let name = format!("Object{source}");
        lane.names.push(crate::records::FeatureInputName {
            id: format!("name-{ordinal}"),
            parent: "lane".into(),
            ordinal,
            offset: u64::try_from(payload.len()).unwrap(),
            object_id: ObjectId::from_value(source),
            value: name.clone(),
        });
        payload.extend(name_record(&name));
        payload.extend([0; 28]);
        payload.extend(u16::to_le_bytes(word));
        let mut record = feature(&name, Some(&source.to_string()), ordinal);
        record.input_class = Some(class.into());
        features.push(record);
    }
    payload.truncate(payload.len() - cut);
    lane.native_payload = payload.into();
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features,
    }];
    crate::resolved_features::reference_geometry::enrich_history_sketch_block_references(
        &mut histories,
        &[lane],
        &[],
        &mut StreamVotes::default(),
    );
    [4, 5].map(|at: usize| {
        histories[0].features[at]
            .properties
            .get("BlockDefinition")
            .cloned()
    })
}

#[test]
fn a_repeated_block_instance_binds_the_definition_that_its_index_names() {
    let bound = |indices, cut| indexed_definitions(indices, cut);
    let named = |source: &str| Some(source.to_owned());
    assert_eq!(bound([0x20, 0x15], 0), [named("700"), named("650")]);
    assert_eq!(bound([0x15, 0x20], 0), [named("650"), named("700")]);
    for unread in [0, 0x7fff] {
        assert_eq!(bound([0x20, unread], 0), [None, None], "{unread:#x}");
    }
    assert_eq!(bound([0x20, 0x15], 1), [None, None]);
}

#[test]
fn a_block_instance_origin_can_hold_a_rounded_third_component() {
    const IDENTITY: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    for (height, placed) in [
        (4.5e-17_f64, true),
        (1.0e-12, true),
        (1.1e-12, false),
        (-1.1e-12, false),
    ] {
        let mut payload = block_instance_payload(25, 1, 0, IDENTITY);
        payload[8 + 160..8 + 168].copy_from_slice(&height.to_le_bytes());
        let mut lane = feature_input_lane("lane", None);
        lane.native_payload = payload.into();
        let mut histories = block_instance_history("25");
        crate::resolved_features::reference_geometry::enrich_history_sketch_block_references(
            &mut histories,
            std::slice::from_ref(&lane),
            &[],
            &mut StreamVotes::default(),
        );
        assert_eq!(
            histories[0].features[0]
                .properties
                .contains_key("BlockAxes"),
            placed,
            "{height}"
        );
    }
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
        &mut StreamVotes::default(),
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
        &mut StreamVotes::default(),
    );
    assert!(!histories[0].features[0]
        .properties
        .contains_key("BlockOrigin"));
}

#[test]
fn a_block_instance_takes_the_placement_of_the_active_configuration() {
    const IDENTITY: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    const QUARTER_TURN: [f64; 9] = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let lanes = [("0", IDENTITY), ("1", QUARTER_TURN), ("2", IDENTITY)].map(|(slot, rows)| {
        let mut lane = feature_input_lane(slot, Some(slot));
        lane.native_payload = block_instance_payload(25, 0, 0, rows).into();
        lane
    });
    for (active, axes) in [
        (Some(0), "1,0,0,0,1,0,0,0,1"),
        (Some(1), "0,1,0,-1,0,0,0,0,1"),
        (None, "1,0,0,0,1,0,0,0,1"),
    ] {
        let mut histories = block_instance_history("25");
        let mut votes = StreamVotes::new(active);
        crate::resolved_features::reference_geometry::enrich_history_sketch_block_references(
            &mut histories,
            &lanes,
            &[],
            &mut votes,
        );
        assert_eq!(histories[0].features[0].properties["BlockAxes"], axes);
        assert_eq!(votes.loss().is_some(), active.is_none());
    }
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
            &mut StreamVotes::default(),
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
    assert_eq!(crate::records::principal_plane(&plane), None);
    plane.input_class = Some("moRefPlane_c".into());
    assert_eq!(
        crate::records::principal_plane(&plane),
        Some(crate::classification::PrincipalPlane::Front)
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
    let planes = PrincipalPlanes::new(&features);

    assert_eq!(planes.of(&front), None);
    assert_eq!(planes.of(&top), None);
    assert_eq!(planes.of(&right), None);
}
#[test]
fn legacy_principal_plane_requires_a_complete_matching_triplet() {
    let front = feature("front", Some("2"), 0);
    let top = feature("top", Some("3"), 1);
    let right = feature("right", Some("4"), 2);
    let mut features = [front.clone(), top, right];
    assert_eq!(
        PrincipalPlanes::new(&features).of(&front),
        Some(crate::classification::PrincipalPlane::Front)
    );

    features[2].kind = "Different".into();
    assert_eq!(PrincipalPlanes::new(&features).of(&front), None);
}
#[test]
fn a_repeated_source_id_leaves_the_legacy_principal_planes() {
    let front = feature("front", Some("2"), 0);
    let top = feature("top", Some("3"), 1);
    let right = feature("right", Some("4"), 2);
    let mut extrusion = feature("extrusion", Some("3"), 3);
    extrusion.xml_tag = "Extrusion".into();
    let mut layer = feature("layer", Some("4"), 4);
    layer.xml_tag = "Layer".into();
    let features = [front, top.clone(), right.clone(), extrusion.clone(), layer];
    let planes = PrincipalPlanes::new(&features);
    assert_eq!(
        planes.of(&top),
        Some(crate::classification::PrincipalPlane::Top)
    );
    assert_eq!(
        planes.of(&right),
        Some(crate::classification::PrincipalPlane::Right)
    );
    assert_eq!(planes.of(&extrusion), None);
}

#[test]
fn two_plane_records_with_one_source_id_leave_no_legacy_principal_plane() {
    let records = [
        ("front", "2"),
        ("top", "3"),
        ("second", "3"),
        ("right", "4"),
    ];
    let mut features = records
        .into_iter()
        .zip(0..)
        .map(|((name, source), ordinal)| feature(name, Some(source), ordinal))
        .collect::<Vec<_>>();
    let found = |features: &[crate::records::Feature]| {
        let planes = PrincipalPlanes::new(features);
        features
            .iter()
            .filter_map(|record| planes.of(record))
            .count()
    };
    assert_eq!(found(&features), 0);
    features.remove(2);
    assert_eq!(found(&features), 3);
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
        PrincipalPlanes::new(&records).of(&front),
        Some(crate::classification::PrincipalPlane::Front)
    );

    let mut unbounded = records.clone();
    unbounded[3].kind = unbounded[0].kind.clone();
    assert_eq!(PrincipalPlanes::new(&unbounded).of(&front), None);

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
    assert_eq!(PrincipalPlanes::new(&ambiguous).of(&ambiguous[0]), None);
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
fn cut_list_item_and_its_quantity_are_tree_nodes() {
    let mut item = feature("item", Some("100"), 0);
    item.kind = "Cut-List-Item".into();
    item.name = "Sheet<3>".into();
    assert_eq!(feature_tree_node_role(&item, &[]), None);
    item.input_class = Some("moCutListFolder_c".into());
    let mut quantity = feature("quantity", None, 1);
    quantity.xml_tag = "Quantity".into();
    quantity.kind = "Quantity".into();
    quantity.name.clear();
    quantity.text = Some("0".into());
    quantity.tree_parent = Some(crate::records::TreeParent::Record {
        record_id: "item".into(),
        source_id: item.source_id,
    });
    let roster = [item.clone(), quantity.clone()];
    assert_eq!(
        feature_tree_node_role(&item, &roster),
        Some(TreeNodeRole::CutListItem)
    );
    assert_eq!(
        feature_tree_node_role(&quantity, &roster),
        Some(TreeNodeRole::CutListQuantity)
    );

    let mut other_parent = roster.clone();
    other_parent[0].input_class = None;
    assert_eq!(feature_tree_node_role(&quantity, &other_parent), None);
    assert_eq!(feature_tree_node_role(&quantity, &[]), None);
}

fn mate_reference_group(entry_kind: &str, opener_kind: &str) -> Vec<Feature> {
    let mut entry = feature("entry", Some("36"), 0);
    entry.kind = entry_kind.into();
    entry.name = entry_kind.into();
    let mut opener = feature("opener", Some("37"), 1);
    opener.kind = opener_kind.into();
    opener.name = "group".into();
    let mut closer = feature("closer", Some("38"), 2);
    closer.kind = "Folder".into();
    closer.name = "group___EndTag___".into();
    vec![entry, opener, closer]
}

#[test]
fn a_mate_reference_group_has_the_mate_references_role_in_each_node() {
    let group = mate_reference_group("any token", "MateReferences");
    for node in &group {
        assert_eq!(
            feature_tree_node_role(node, &group),
            Some(TreeNodeRole::MateReferences),
            "{}",
            node.id
        );
    }
}

#[test]
fn a_node_outside_a_mate_reference_group_has_no_role() {
    let mut roster = mate_reference_group("any token", "MateReferences");
    let mut before = feature("before", Some("30"), 0);
    before.kind = "Other".into();
    for node in &mut roster {
        node.ordinal += 1;
    }
    roster.insert(0, before.clone());
    assert_eq!(feature_tree_node_role(&before, &roster), None);
    let mut after = feature("after", Some("39"), 4);
    after.kind = "Other".into();
    roster.push(after.clone());
    assert_eq!(feature_tree_node_role(&after, &roster), None);
}

#[test]
fn the_node_before_a_mate_reference_group_is_its_entry_where_its_name_states_its_type() {
    let role = |name: &str| {
        let mut group = mate_reference_group("Default", "MateReferences");
        group[0].name = name.into();
        feature_tree_node_role(&group[0], &group)
    };
    for name in ["Default", "Default-<2>"] {
        assert_eq!(role(name), Some(TreeNodeRole::MateReferences), "{name}");
    }
    for name in ["Notes", "Default-2", "Default-<>", "Default-<x>"] {
        assert_eq!(role(name), None, "{name}");
    }
}

#[test]
fn a_group_opener_without_its_end_tag_folder_has_no_role() {
    let mut roster = mate_reference_group("any token", "MateReferences");
    roster[2].name = "other___EndTag___".into();
    for node in &roster {
        assert_eq!(feature_tree_node_role(node, &roster), None, "{}", node.id);
    }
    let mut renamed = mate_reference_group("any token", "Other");
    renamed[2].name = "group___EndTag___".into();
    for node in &renamed {
        assert_eq!(feature_tree_node_role(node, &renamed), None, "{}", node.id);
    }
}

#[test]
fn a_mate_reference_node_with_a_class_or_a_parameter_has_no_role() {
    let mut roster = mate_reference_group("any token", "MateReferences");
    roster[0].input_class = Some("moRefPlane_c".into());
    assert_eq!(feature_tree_node_role(&roster[0], &roster), None);
    assert_eq!(
        feature_tree_node_role(&roster[1], &roster),
        Some(TreeNodeRole::MateReferences)
    );
    roster[0].input_class = None;
    roster[0]
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D1"), "1".to_owned());
    assert_eq!(feature_tree_node_role(&roster[0], &roster), None);
}

#[test]
fn a_light_with_a_reserved_source_id_has_no_assumed_role() {
    let mut roster = [
        ("7", "moDocsFolder_c"),
        ("8", "moCommentsFolder_c"),
        ("9", "moSolidBodyFolder_c"),
        ("10", "moSurfaceBodyFolder_c"),
    ]
    .into_iter()
    .zip(0..)
    .map(|((source, class), ordinal)| {
        let mut folder = feature("folder", Some(source), ordinal);
        folder.input_class = Some(class.into());
        folder
    })
    .collect::<Vec<_>>();
    let mut reserved = feature("reserved", Some("13"), 4);
    reserved.kind = "Directional".into();
    let mut plain = feature("plain", Some("13"), 4);
    plain.kind = "Directional".into();
    roster.push(reserved.clone());
    assert_eq!(
        feature_tree_node_role(&reserved, &roster),
        Some(TreeNodeRole::DirectionalLight)
    );
    assert!(!scene_role_is_assumed(&reserved, &roster));
    assert!(scene_role_is_assumed(&plain, std::slice::from_ref(&plain)));
}

#[test]
fn scene_type_roles_require_empty_classless_records_and_ignore_names() {
    let mut node = feature("Gerichtet1", Some("91"), 0);
    assert_eq!(feature_tree_node_role(&node, &[]), None);
    node.kind = "Gerichtet1".into();
    assert_eq!(
        feature_tree_node_role(&node, &[]),
        Some(TreeNodeRole::DirectionalLight)
    );
    node.input_class = Some("moExtrusion_c".into());
    assert_eq!(feature_tree_node_role(&node, &[]), None);
    node.input_class = None;
    node.text = Some("operand".into());
    assert_eq!(feature_tree_node_role(&node, &[]), None);
}

/// Two objects have the number 7: a binder and a sketch of an inserted part.
#[test]
fn a_walked_class_of_a_shared_number_is_that_of_the_object_with_the_name() {
    let records = ["Binder", "Sketch1", "Other"].map(|name| feature(name, Some("7"), 0));
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: records.to_vec(),
    }];
    let shared = [
        ("Binder", "moDocsFolder_c"),
        ("Sketch1", "moProfileFeature_c"),
    ];
    let shared = shared.map(|(name, class)| ((7, name.to_owned()), class.to_owned()));
    let design = DesignClasses {
        walked: WalkedClasses {
            by_object: HashMap::new(),
            shared: HashMap::from(shared),
        },
        ..DesignClasses::default()
    };
    enrich_design_classes(&mut histories, &design);
    let features = histories[0].features.iter();
    let classes = features.map(|feature| feature.input_class.as_deref());
    assert_eq!(
        classes.collect::<Vec<_>>(),
        [Some("moDocsFolder_c"), Some("moProfileFeature_c"), None]
    );
}
