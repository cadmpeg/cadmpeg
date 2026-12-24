// SPDX-License-Identifier: Apache-2.0

use crate::test_support;
use crate::test_support::decode;

fn loss_codes(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

#[test]
fn full_decode_states_the_feature_order_as_one_timeline() {
    use cadmpeg_ir::design::container::{Container, OrderedKind};
    use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
    use cadmpeg_ir::design::refs::Member;
    use test_support::Feature;

    let result = decode(test_support::feature_document(&[
        Feature::Part("JMProtrusionFunction"),
        Feature::Part("JMRevolvedProtrusionFunction"),
        Feature::Group,
        Feature::Part("JMCutoutFunction"),
        Feature::Part("JMMysteryFunction"),
        Feature::Part("JMRoundFunction"),
    ]));
    let design = &result.ir().design;
    assert_eq!(design.containers.len(), 1);
    let Container::Ordered { kind, members, .. } = &design.containers[0] else {
        panic!("the timeline is an ordered container");
    };
    assert_eq!(kind, &OrderedKind::Timeline);
    let ordered: Vec<&FeatureOperation> = members
        .iter()
        .map(|member| {
            let Member::Feature(id) = member else {
                panic!("a timeline member is a feature");
            };
            &design
                .features
                .iter()
                .find(|feature| &feature.id == id)
                .unwrap()
                .definition
                .operation
        })
        .collect();
    let family = FeatureOperation::unresolved;
    assert_eq!(ordered.len(), 6);
    assert_eq!(*ordered[0], family(OperationFamily::Extrude));
    assert_eq!(*ordered[1], family(OperationFamily::Revolve));
    assert_eq!(*ordered[2], family(OperationFamily::Pattern));
    assert_eq!(*ordered[3], family(OperationFamily::Extrude));
    assert!(matches!(
        ordered[4],
        FeatureOperation::Native { kind, .. } if kind.as_str() == "solidedge:JMMysteryFunction"
    ));
    assert_eq!(*ordered[5], family(OperationFamily::Fillet));
    assert_eq!(design.scopes.len(), 1);
    assert_eq!(
        design.scopes[0].definition,
        result.ir().model.product_definitions[0].id
    );
    assert_eq!(
        &design.scopes[0].roots,
        &[design.containers[0].id().clone()]
    );
    let codes = loss_codes(&result);
    for code in [
        "feature.operands-pending",
        "feature.suppression-unread",
        "feature.kind-unknown",
        "body.decode-pending",
    ] {
        assert_eq!(
            codes.iter().filter(|found| *found == code).count(),
            1,
            "{code}"
        );
    }
    assert!(!codes.iter().any(|code| code == "feature.storage-unread"));
    assert!(!codes.iter().any(|code| code == "feature.rollback-unread"));
}

#[test]
fn full_decode_of_a_document_without_features_states_no_design() {
    let result = decode(test_support::feature_document(&[]));
    assert!(result.ir().design.scopes.is_empty());
    assert!(result.ir().design.features.is_empty());
    let codes = loss_codes(&result);
    assert!(!codes.iter().any(|code| code.starts_with("feature.")));
}

#[test]
fn full_decode_reports_a_psm_stream_that_does_not_parse() {
    let streams = vec![
        ("PSMcluster0", vec![0_u8; 40]),
        ("PSMspacemap/0x00000000", b"nope".to_vec()),
        ("PSMclustertable", test_support::cluster_table(&[0])),
        ("PSMtypetable", vec![1_u8; 10]),
    ];
    let result = decode(test_support::document(&streams));
    assert!(loss_codes(&result).contains(&"feature.storage-unread".to_owned()));
    assert!(result.ir().design.features.is_empty());
}

#[test]
fn full_decode_without_readable_cluster_table_assumes_space_map_zero() {
    use test_support::{cluster_and_map, document, navigator_body, part_body, type_table, Object};
    let objects = [
        Object {
            id: 1,
            form: 0,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
        Object {
            id: 2,
            form: 1,
            flags: 0,
            body: navigator_body([10, 11, 12], &[1]),
        },
    ];
    let (cluster, map) = cluster_and_map(&objects);
    let types = type_table(&["CLSID_JMPart", "FeatureNavigatorObject"], &[]);
    let absent = document(&[
        ("PSMcluster0", cluster.clone()),
        ("PSMspacemap/0x00000000", map.clone()),
        ("PSMtypetable", types.clone()),
    ]);
    let malformed = document(&[
        ("PSMcluster0", cluster.clone()),
        ("PSMspacemap/0x00000000", map.clone()),
        ("PSMclustertable", b"bad".to_vec()),
        ("PSMtypetable", types.clone()),
    ]);
    let unreadable = test_support::break_stream(
        document(&[
            ("PSMcluster0", cluster),
            ("PSMspacemap/0x00000000", map),
            ("PSMclustertable", test_support::cluster_table(&[0])),
            ("PSMtypetable", types),
        ]),
        "PSMclustertable",
    );
    for (case, bytes) in [
        ("absent", absent),
        ("malformed", malformed),
        ("unreadable", unreadable),
    ] {
        let result = decode(bytes);
        assert_eq!(result.ir().design.features.len(), 1, "{case}");
        let codes = loss_codes(&result);
        let expected_note = crate::loss::SolidEdgeLossCode::ContainerClusterTableAssumed.note("");
        let expected_code = expected_note.code.local_code();
        assert_eq!(
            codes
                .iter()
                .filter(|code| code.as_str() == expected_code)
                .count(),
            1,
            "{case}: {codes:?}"
        );
        assert!(!codes.iter().any(|code| code == "feature.storage-unread"));
    }
}

#[test]
fn full_decode_with_absent_cluster_table_refuses_multi_map_cluster() {
    use test_support::{document, part_body, type_table};
    let id_c0 = 1_u32;
    let id_c3 = (3_u32 << 13) | 1;
    let mut cluster = 0x6c90_f544_u32.to_le_bytes().to_vec();
    cluster.extend_from_slice(&2_u32.to_le_bytes());
    let off0 = u32::try_from(cluster.len()).unwrap();
    let part = part_body("JMProtrusionFunction");
    cluster.extend_from_slice(&0x5151_u16.to_le_bytes());
    cluster.extend_from_slice(&0_u16.to_le_bytes());
    cluster.extend_from_slice(&id_c0.to_le_bytes());
    cluster.extend_from_slice(&part);
    cluster.extend_from_slice(&0x5151_u16.to_le_bytes());
    cluster.extend_from_slice(&0_u16.to_le_bytes());
    cluster.extend_from_slice(&id_c3.to_le_bytes());
    cluster.extend_from_slice(&part);

    let mut map = b"sseg".to_vec();
    map.extend_from_slice(&1_u16.to_le_bytes());
    map.extend_from_slice(&0_u16.to_le_bytes());
    map.extend_from_slice(&0_u16.to_le_bytes());
    map.extend_from_slice(&0_u16.to_le_bytes());
    map.extend_from_slice(&16_u16.to_le_bytes());
    map.extend_from_slice(&off0.to_le_bytes());
    map.extend_from_slice(&id_c0.to_le_bytes());
    map.extend_from_slice(&0_u16.to_le_bytes());
    map.extend_from_slice(&0_u16.to_le_bytes());
    map.extend_from_slice(&0_u16.to_le_bytes());
    map.extend_from_slice(&0_u16.to_le_bytes());

    let result = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMtypetable", type_table(&["CLSID_JMPart"], &[])),
    ]));
    assert!(result.ir().design.features.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.local_code() == "feature.storage-unread"
            && loss.message.contains("does not match its space map")
    }));
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "container.cluster-table-assumed"));
}

#[test]
fn full_decode_with_valid_cluster_table_naming_missing_map_stays_error() {
    use test_support::{cluster_and_map, document, part_body, type_table, Object};
    let (cluster, map) = cluster_and_map(&[Object {
        id: 1,
        form: 0,
        flags: 0,
        body: part_body("JMProtrusionFunction"),
    }]);
    let result = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", test_support::cluster_table(&[0, 3])),
        ("PSMtypetable", type_table(&["CLSID_JMPart"], &[])),
    ]));
    assert!(result.ir().design.features.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.local_code() == "feature.storage-unread"
            && loss.message.contains("PSMspacemap/0x00006000 is absent")
    }));
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "container.cluster-table-assumed"));
}

#[test]
fn unparseable_cluster_table_deviations_fall_back_to_space_map_zero() {
    use test_support::{
        cluster_and_map, cluster_table, document, navigator_body, part_body, type_table, Object,
    };

    let objects = [
        Object {
            id: 10,
            form: 0,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
        Object {
            id: 5000,
            form: 1,
            flags: 0,
            body: navigator_body([1, 2, 3], &[10]),
        },
        Object {
            id: 1,
            form: 2,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 2,
            form: 2,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 3,
            form: 2,
            flags: 0,
            body: vec![0; 8],
        },
    ];
    let (cluster, map) = cluster_and_map(&objects);
    let types = type_table(
        &[
            "CLSID_JMPart",
            "CLSID_JMFeatureNavigator",
            "ReferencePlaneObject",
        ],
        &[],
    );
    for tweak in 0..3 {
        let mut ct = cluster_table(&[0]);
        match tweak {
            0 => ct[16] = 2,
            1 => ct[17..19].copy_from_slice(&1_u16.to_le_bytes()),
            _ => ct.push(0),
        }
        let result = decode(document(&[
            ("PSMcluster0", cluster.clone()),
            ("PSMspacemap/0x00000000", map.clone()),
            ("PSMclustertable", ct),
            ("PSMtypetable", types.clone()),
        ]));
        assert_eq!(result.ir().design.features.len(), 1);
        assert_eq!(
            loss_codes(&result)
                .iter()
                .filter(|code| code.as_str() == "container.cluster-table-assumed")
                .count(),
            1
        );
    }
}

#[test]
fn full_decode_reports_the_opaque_navigator_tail() {
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "FeatureNavigatorObject",
    ];
    for tail in [0, 32] {
        let mut objects: Vec<_> = (1..=3)
            .map(|id| test_support::Object {
                id,
                form: 0,
                flags: 0,
                body: vec![0; 8],
            })
            .collect();
        objects.push(test_support::Object {
            id: 10,
            form: 1,
            flags: 0,
            body: test_support::part_body("JMHoleFunction"),
        });
        let mut body = test_support::navigator_body([1, 2, 3], &[10]);
        body.extend(&[0x5a; 32][..tail]);
        objects.push(test_support::Object {
            id: 5000,
            form: 2,
            flags: 0,
            body,
        });
        let (cluster, map) = test_support::cluster_and_map(&objects);
        let streams = [
            ("PSMcluster0", cluster),
            ("PSMspacemap/0x00000000", map),
            ("PSMclustertable", test_support::cluster_table(&[0])),
            ("PSMtypetable", test_support::type_table(&classes, &[])),
        ];
        let result = decode(test_support::document(&streams));
        assert_eq!(result.ir().design.features.len(), 1);
        assert_eq!(
            loss_codes(&result).contains(&"feature.navigator-tail-unread".to_owned()),
            tail == 32
        );
    }
}

#[test]
fn full_decode_reports_features_without_a_navigator() {
    let classes = ["ReferencePlaneObject", "CLSID_JMPart"];
    let objects = [
        test_support::Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        test_support::Object {
            id: 2,
            form: 1,
            flags: 0,
            body: test_support::part_body("JMHoleFunction"),
        },
    ];
    let (cluster, map) = test_support::cluster_and_map(&objects);
    let streams = [
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", test_support::cluster_table(&[0])),
        ("PSMtypetable", test_support::type_table(&classes, &[])),
    ];
    let result = decode(test_support::document(&streams));
    assert!(loss_codes(&result).contains(&"feature.navigator-absent".to_owned()));
    // The same cluster with no feature class, as an assembly states it, adds
    // no loss.
    let objects = [test_support::Object {
        id: 1,
        form: 0,
        flags: 0,
        body: vec![0; 8],
    }];
    let (cluster, map) = test_support::cluster_and_map(&objects);
    let streams = [
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", test_support::cluster_table(&[0])),
        ("PSMtypetable", test_support::type_table(&classes[..1], &[])),
    ];
    let result = decode(test_support::document(&streams));
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code.starts_with("feature.")));
}

#[test]
fn full_decode_states_folder_members_as_features_and_reports_the_folder() {
    use test_support::Feature;

    let result = decode(test_support::feature_document(&[
        Feature::Part("JMProtrusionFunction"),
        Feature::Other("CLSID_JMFeatureGroup"),
        Feature::Part("JMCutoutFunction"),
    ]));
    assert_eq!(result.ir().design.features.len(), 2);
    let codes = loss_codes(&result);
    assert!(codes.iter().any(|code| code == "feature.folder-unread"));
    assert!(!codes.iter().any(|code| code == "feature.kind-unknown"));
}

/// The timeline container and the suppressed state of its features.
fn timeline_of(
    result: &cadmpeg_ir::codec::DecodeResult,
) -> (&cadmpeg_ir::design::container::Container, Vec<Option<bool>>) {
    use cadmpeg_ir::design::dimension::Dimension;
    let design = &result.ir().design;
    let suppressed = design
        .features
        .iter()
        .map(|feature| match &feature.suppressed {
            Some(Dimension::Literal(value)) => Some(*value),
            _ => None,
        })
        .collect();
    (&design.containers[0], suppressed)
}

#[test]
fn full_decode_states_suppression_from_the_part_state_word() {
    use test_support::Feature;

    let result = decode(test_support::feature_document(&[
        Feature::PartState("JMProtrusionFunction", 0x10),
        Feature::PartState("JMCutoutFunction", 0x00),
        Feature::PartState("JMHoleFunction", 0x02),
    ]));
    let (_, suppressed) = timeline_of(&result);
    assert_eq!(suppressed, vec![Some(true), Some(false), Some(false)]);
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "feature.suppression-unread"));
}

#[test]
fn full_decode_states_group_suppression_from_the_group_state_word() {
    use test_support::Feature;

    let result = decode(test_support::feature_document(&[
        Feature::GroupState(1),
        Feature::GroupState(0),
        Feature::PartState("JMHoleFunction", 0x10),
    ]));
    let (_, suppressed) = timeline_of(&result);
    assert_eq!(suppressed, vec![Some(true), Some(false), Some(true)]);
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "feature.suppression-unread"));
}

#[test]
fn full_decode_names_a_folder_from_the_names_stream() {
    use cadmpeg_ir::design::container::Container;
    use test_support::Feature;

    // The folder is object 11.
    let features = [
        Feature::Part("JMProtrusionFunction"),
        Feature::Folder(&[12, 13]),
        Feature::Part("JMCutoutFunction"),
        Feature::Part("JMHoleFunction"),
    ];
    let result = decode(test_support::feature_document_named(
        &features,
        None,
        &[(10, "Protrusion 1"), (11, "Housing"), (12, "Cut 1")],
    ));
    let (Container::Ordered { folders, .. }, _) = timeline_of(&result) else {
        panic!("the timeline is an ordered container");
    };
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].name.as_deref(), Some("Housing"));
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "feature.folder-name-unread"));
    // A names stream with no record of the folder leaves it unnamed.
    let result = decode(test_support::feature_document_named(
        &features,
        None,
        &[(10, "Protrusion 1")],
    ));
    let (Container::Ordered { folders, .. }, _) = timeline_of(&result) else {
        panic!("the timeline is an ordered container");
    };
    assert_eq!(folders[0].name, None);
    assert_eq!(
        loss_codes(&result)
            .iter()
            .filter(|code| *code == "feature.folder-name-unread")
            .count(),
        1
    );
}

#[test]
fn full_decode_reports_one_suppression_note_for_unreadable_states() {
    use test_support::Feature;

    let result = decode(test_support::feature_document(&[
        Feature::Group,
        Feature::Group,
    ]));
    let (_, suppressed) = timeline_of(&result);
    assert_eq!(suppressed, vec![None, None]);
    let codes = loss_codes(&result);
    assert_eq!(
        codes
            .iter()
            .filter(|code| *code == "feature.suppression-unread")
            .count(),
        1
    );
}

fn rollback_of(
    result: &cadmpeg_ir::codec::DecodeResult,
) -> Option<cadmpeg_ir::design::container::Rollback> {
    use cadmpeg_ir::design::container::Container;
    let (Container::Ordered { rollback, .. }, _) = timeline_of(result) else {
        panic!("the timeline is an ordered container");
    };
    rollback.clone()
}

#[test]
fn full_decode_states_rollback_from_the_navigator_last_feature() {
    use cadmpeg_ir::design::container::{Container, Rollback};
    use cadmpeg_ir::design::refs::{Member, Position};
    use test_support::Feature;

    let features = [
        Feature::Part("JMProtrusionFunction"),
        Feature::Part("JMCutoutFunction"),
        Feature::Part("JMHoleFunction"),
    ];
    // The middle feature is the last built one: the final feature is rolled
    // back.
    let result = decode(test_support::feature_document_last(&features, Some(11)));
    let (Container::Ordered { members, .. }, _) = timeline_of(&result) else {
        panic!("the timeline is an ordered container");
    };
    assert_eq!(
        rollback_of(&result),
        Some(Rollback::Before(members[2].clone()))
    );
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "feature.rollback-unread"));
    // The final feature is the last built one: nothing is rolled back.
    let result = decode(test_support::feature_document_last(&features, Some(12)));
    assert_eq!(rollback_of(&result), Some(Rollback::End));
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "feature.rollback-unread"));
    // An identifier that no listed feature carries states no rollback and a
    // loss. The part's bodies are the state after the timeline.
    let result = decode(test_support::feature_document_last(&features, Some(99)));
    assert_eq!(rollback_of(&result), None);
    let (timeline, _) = timeline_of(&result);
    let [scope] = result.ir().design.scopes.as_slice() else {
        panic!("the part has one design scope");
    };
    let states: Vec<_> = scope.current.iter().map(|state| &state.at).collect();
    assert_eq!(
        states,
        [&Position::After(Member::Container(timeline.id().clone()))]
    );
    assert_eq!(scope.unstated, None);
    assert_eq!(
        loss_codes(&result)
            .iter()
            .filter(|code| *code == "feature.rollback-unread")
            .count(),
        1
    );
}

#[test]
fn full_decode_states_a_folder_over_consecutive_features() {
    use cadmpeg_ir::design::container::Container;
    use test_support::Feature;

    // Object identifiers are 10 + the listed position: the folder is 11, its
    // members 12 and 13 are timeline features 1 and 2.
    let result = decode(test_support::feature_document(&[
        Feature::Part("JMProtrusionFunction"),
        Feature::Folder(&[12, 13]),
        Feature::Part("JMCutoutFunction"),
        Feature::Part("JMHoleFunction"),
    ]));
    let (Container::Ordered { folders, .. }, _) = timeline_of(&result) else {
        panic!("the timeline is an ordered container");
    };
    assert_eq!(folders.len(), 1);
    assert_eq!((folders[0].first, folders[0].last), (1, 2));
    assert_eq!(folders[0].name, None);
    let codes = loss_codes(&result);
    assert_eq!(
        codes
            .iter()
            .filter(|code| *code == "feature.folder-name-unread")
            .count(),
        1
    );
    assert!(!codes.iter().any(|code| code == "feature.folder-unread"));
}

#[test]
fn full_decode_reports_a_folder_that_is_not_a_run_of_features() {
    use cadmpeg_ir::design::container::Container;
    use test_support::Feature;

    let cases: [&[Feature<'_>]; 2] = [
        // Members 10 and 13 are timeline features 0 and 2.
        &[
            Feature::Part("JMProtrusionFunction"),
            Feature::Folder(&[10, 13]),
            Feature::Part("JMCutoutFunction"),
            Feature::Part("JMHoleFunction"),
        ],
        // The pair marker is 2.
        &[
            Feature::FolderBadMarker(&[11]),
            Feature::Part("JMCutoutFunction"),
        ],
    ];
    for features in cases {
        let result = decode(test_support::feature_document(features));
        let (Container::Ordered { folders, .. }, _) = timeline_of(&result) else {
            panic!("the timeline is an ordered container");
        };
        assert!(folders.is_empty());
        let codes = loss_codes(&result);
        assert_eq!(
            codes
                .iter()
                .filter(|code| *code == "feature.folder-unread")
                .count(),
            1
        );
    }
}

#[test]
fn full_decode_reports_each_unreadable_feature_when_none_decode() {
    let objects = [test_support::Object {
        id: 5,
        form: 0,
        flags: 0,
        body: test_support::navigator_body([1, 2, 3], &[44, 45]),
    }];
    let (cluster, map) = test_support::cluster_and_map(&objects);
    let result = decode(test_support::document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", test_support::cluster_table(&[0])),
        ("PSMtypetable", test_support::type_table(&["Nav"], &[])),
    ]));
    assert!(result.ir().design.features.is_empty());
    assert_eq!(
        loss_codes(&result)
            .iter()
            .filter(|code| *code == "feature.storage-unread")
            .count(),
        3
    );
}

#[test]
fn only_folder_navigator_reports_no_feature() {
    let result = decode(test_support::feature_document(&[
        test_support::Feature::Other("CLSID_JMFeatureGroup"),
    ]));
    assert!(result.ir().design.features.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.storage-unread"
            && loss.message.contains("state no feature")));
}

#[test]
fn full_decode_reports_legacy_feature_storage_without_a_navigator() {
    for class in ["PartObject", "JMPartOwner"] {
        let (cluster, map) = test_support::cluster_and_map(&[test_support::Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        }]);
        let result = decode(test_support::document(&[
            ("PSMcluster0", cluster),
            ("PSMspacemap/0x00000000", map),
            ("PSMclustertable", test_support::cluster_table(&[0])),
            ("PSMtypetable", test_support::type_table(&[class], &[])),
        ]));
        assert!(loss_codes(&result).contains(&"feature.navigator-absent".to_owned()));
        assert!(result.ir().design.features.is_empty());
    }
}

#[test]
fn full_decode_reports_missing_feature_storage() {
    for (map, types) in [(false, false), (true, false), (false, true)] {
        let mut streams = vec![
            ("PSMcluster0", vec![0_u8; 40]),
            ("PSMclustertable", test_support::cluster_table(&[0])),
        ];
        if map {
            streams.push(("PSMspacemap/0x00000000", b"nope".to_vec()));
        }
        if types {
            streams.push(("PSMtypetable", vec![1_u8; 10]));
        }
        let result = decode(test_support::document(&streams));
        assert!(result.ir().design.features.is_empty());
        assert_eq!(
            loss_codes(&result)
                .iter()
                .filter(|code| code.as_str() == "feature.storage-unread")
                .count(),
            1
        );
    }
}

#[test]
fn full_decode_reports_an_older_navigator_without_part_objects() {
    let objects = [test_support::Object {
        id: 42,
        form: 0,
        flags: 0,
        body: vec![0; 216],
    }];
    let (cluster, map) = test_support::cluster_and_map(&objects);
    let streams = [
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", test_support::cluster_table(&[0])),
        (
            "PSMtypetable",
            test_support::type_table(&["Feature Navigator View"], &[]),
        ),
    ];
    let result = decode(test_support::document(&streams));
    assert!(result.ir().design.features.is_empty());
    let codes = loss_codes(&result);
    assert!(codes.iter().any(|code| code == "feature.storage-unread"));
    assert!(!codes.iter().any(|code| code == "feature.navigator-absent"));
}

#[test]
fn a_chain_through_a_construction_object_names_its_assumption() {
    use test_support::{cluster_and_map, document, part_body, type_table, Object};

    let chained = |id: u32, form, function, previous: u32| {
        let mut body = part_body(function);
        body.resize(body.len() + 40, 0);
        body.extend_from_slice(&previous.to_le_bytes());
        Object {
            id,
            form,
            flags: 0,
            body,
        }
    };
    let (cluster, map) = cluster_and_map(&[
        chained(7, 0, "JMHoleFunction", 31),
        chained(20, 1, "JMIntersectionCurveAssocFunc", 0),
        chained(31, 0, "JMMultiSweepProtrusionFunction", 20),
        chained(60, 1, "JMExtrudedSurfaceAssocFunc", 0),
    ]);
    let result = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", test_support::cluster_table(&[0])),
        (
            "PSMtypetable",
            type_table(&["PartObject", "Construction object"], &[]),
        ),
    ]));
    let ids: Vec<_> = result
        .ir()
        .design
        .features
        .iter()
        .map(|feature| feature.id.clone())
        .collect();
    assert_eq!(ids, [20, 31, 7].map(crate::features::feature_id));
    let assumed: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "feature.chain-assumed")
        .collect();
    assert_eq!(assumed.len(), 1);
    assert!(assumed[0]
        .message
        .contains("the chain passes through construction objects"));
    assert!(assumed[0]
        .message
        .contains("1 group or construction object"));
}

#[test]
fn a_pattern_group_without_a_carrier_is_a_folder_and_names_its_assumption() {
    use cadmpeg_ir::design::container::Container;
    use test_support::{cluster_and_map, document, part_body, type_table, Object};

    let part = |id: u32, function, previous: u32| {
        let mut body = part_body(function);
        body.resize(body.len() + 40, 0);
        body.extend_from_slice(&previous.to_le_bytes());
        Object {
            id,
            form: 0,
            flags: 0,
            body,
        }
    };
    let group = |id: u32, members: [u32; 2], previous: u32| {
        let mut body = 29_u32.to_le_bytes().to_vec();
        body.extend_from_slice(b"JMUserDefinedPatternFunction\0");
        body.resize(body.len() + 32, 0);
        for word in [0x8000_0010, 2, 0x8000_0000, members[0]] {
            body.extend_from_slice(&u32::to_le_bytes(word));
        }
        body.resize(body.len() + 16, 0);
        body.extend_from_slice(&members[1].to_le_bytes());
        body.resize(body.len() + 24, 0);
        body.extend_from_slice(&previous.to_le_bytes());
        Object {
            id,
            form: 1,
            flags: 0,
            body,
        }
    };
    let (cluster, map) = cluster_and_map(&[
        part(7, "JMHoleFunction", 31),
        part(9, "JMHoleFunction", 7),
        part(31, "JMProtrusionFunction", 0),
        group(60, [7, 9], 31),
        group(61, [9, 31], 7),
    ]);
    let placed = |objects: (Vec<u8>, Vec<u8>)| {
        decode(document(&[
            ("PSMcluster0", objects.0),
            ("PSMspacemap/0x00000000", objects.1),
            ("PSMclustertable", test_support::cluster_table(&[0])),
            (
                "PSMtypetable",
                type_table(&["PartObject", "GrouFeatureObject"], &[]),
            ),
        ]))
    };
    let assumed = |result: &cadmpeg_ir::codec::DecodeResult| {
        result
            .report()
            .losses
            .iter()
            .find(|loss| loss.code.local_code() == "feature.chain-assumed")
            .unwrap()
            .message
            .clone()
    };
    let shared = placed((cluster, map));
    let (Container::Ordered { folders, .. }, _) = timeline_of(&shared) else {
        panic!("the timeline is an ordered container");
    };
    assert!(folders.is_empty());
    assert!(assumed(&shared).contains("2 group or construction object(s) have no place"));

    let single = placed(cluster_and_map(&[
        part(7, "JMHoleFunction", 31),
        part(9, "JMHoleFunction", 7),
        part(31, "JMProtrusionFunction", 0),
        group(60, [7, 9], 31),
    ]));
    let ids: Vec<_> = single
        .ir()
        .design
        .features
        .iter()
        .map(|feature| feature.id.clone())
        .collect();
    assert_eq!(ids, [31, 7, 9].map(crate::features::feature_id));
    let (Container::Ordered { folders, .. }, _) = timeline_of(&single) else {
        panic!("the timeline is an ordered container");
    };
    assert_eq!(folders.len(), 1);
    assert_eq!((folders[0].first, folders[0].last), (1, 2));
    let text = assumed(&single);
    assert!(text.contains("1 pattern group(s) with no carrier list parts"));
    assert!(!text.contains("have no place"));
}
