// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::{item_names, navigator, Navigator};
use crate::feature_list::{Kind, Listed};
use crate::psm::{Cluster, SpaceMap, TypeTable};
use crate::test_support::{
    cluster_and_map, feature_document, names_stream, navigator_body, part_body, type_table,
    Feature, Object,
};

fn streams(file: &[u8]) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    use cadmpeg_container::compound::CompoundSnapshot;
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(file, &arena, &policy).unwrap();
    let snapshot = CompoundSnapshot::new(&ctx, root).unwrap();
    let read = |path: &str| {
        let entry = snapshot.stream(path).unwrap();
        snapshot.open(&ctx, entry).unwrap().window().to_vec()
    };
    let streams = (
        read("PSMcluster0"),
        read("PSMspacemap/0x00000000"),
        read("PSMtypetable"),
    );
    ctx.finish_session().unwrap();
    streams
}

fn read(features: &[Feature<'_>]) -> Navigator {
    let (cluster, map, types) = streams(&feature_document(features));
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&cluster, &maps).unwrap();
    navigator(&cluster, &TypeTable::parse(&types).unwrap())
}

fn kinds(navigator: Navigator) -> Vec<Kind> {
    match navigator {
        Navigator::Features { listed, .. } => listed.into_iter().map(|entry| entry.kind).collect(),
        other => panic!("expected features, found {other:?}"),
    }
}

fn with_cluster<T>(
    objects: &[Object],
    classes: &[&str],
    read: impl FnOnce(&Cluster<'_>, &TypeTable) -> T,
) -> T {
    let (cluster, map) = cluster_and_map(objects);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&cluster, &maps).unwrap();
    let types = TypeTable::parse(&type_table(classes, &[])).unwrap();
    read(&cluster, &types)
}

fn kinds_of(objects: &[Object], classes: &[&str]) -> Vec<Kind> {
    with_cluster(objects, classes, |cluster, types| {
        kinds(navigator(cluster, types))
    })
}

fn plane(id: u32) -> Object {
    Object {
        id,
        form: 0,
        flags: 0,
        body: vec![0; 8],
    }
}

#[test]
fn navigator_lists_features_in_tree_order() {
    let found = kinds(read(&[
        Feature::Part("JMCutoutFunction"),
        Feature::Group,
        Feature::Part("JMRoundFunction"),
    ]));
    assert_eq!(
        found,
        vec![
            Kind::Function(Some("JMCutoutFunction".into())),
            Kind::Group,
            Kind::Function(Some("JMRoundFunction".into())),
        ]
    );
}

fn damaged(edit: impl FnOnce(&mut Vec<u8>)) -> Navigator {
    let (cluster, map, types) = streams(&feature_document(&[Feature::Group]));
    let map = SpaceMap::parse(&map).unwrap();
    let nav = map
        .items()
        .iter()
        .find(|item| item.id == 5000)
        .unwrap()
        .offset;
    let mut cluster = cluster;
    let mut object = cluster[nav..].to_vec();
    edit(&mut object);
    cluster.truncate(nav);
    cluster.extend_from_slice(&object);
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&cluster, &maps).unwrap();
    navigator(&cluster, &TypeTable::parse(&types).unwrap())
}

#[test]
fn malformed_navigators_are_unread_not_absent() {
    let name_at = 8 + 4 + 16 + (4 + 8) + (4 + 4) + 147 + 4;
    assert_eq!(damaged(|object| object[name_at] ^= 1), Navigator::Absent);
    assert_eq!(
        damaged(|object| object.truncate(object.len() - 12)),
        Navigator::Unread
    );
    let last = |object: &mut Vec<u8>| {
        let at = object.len() - 4 - 8;
        object[at] = 1;
    };
    assert_eq!(damaged(last), Navigator::Unread);
    assert_eq!(
        damaged(|object| object.extend_from_slice(&[0; 8])),
        Navigator::Unread
    );
    assert!(matches!(
        damaged(|object| object.extend_from_slice(&[0; 4])),
        Navigator::Features { .. }
    ));
}

fn wanted(ids: &[u32]) -> std::collections::BTreeSet<u32> {
    ids.iter().copied().collect()
}

#[test]
fn item_names_reads_non_ascii_names() {
    let stream = names_stream(&[(11, "Gruppe \u{e4}\u{3b1}")]);
    assert_eq!(
        item_names(&stream, &wanted(&[11]))[&11],
        "Gruppe \u{e4}\u{3b1}"
    );
}

#[test]
fn item_names_drops_an_object_that_two_records_name_differently() {
    let stream = names_stream(&[(11, "First"), (11, "Second"), (12, "Same"), (12, "Same")]);
    let names = item_names(&stream, &wanted(&[11, 12]));
    assert_eq!(names.get(&11), None);
    assert_eq!(names[&12], "Same");
}

#[test]
fn folder_count_beyond_its_bytes_is_unread() {
    let mut body = 2_u32.to_le_bytes().to_vec();
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&11_u32.to_le_bytes());
    let object = Object {
        id: 4,
        form: 1,
        flags: 0,
        body,
    };
    let objects = [
        plane(1),
        plane(2),
        plane(3),
        object,
        Object {
            id: 5,
            form: 2,
            flags: 0,
            body: navigator_body([1, 2, 3], &[4]),
        },
    ];
    let classes = ["ReferencePlaneObject", "CLSID_JMFeatureGroup", "Nav"];
    assert_eq!(kinds_of(&objects, &classes), vec![Kind::Folder(None)]);
}

#[test]
fn assembly_copy_with_an_unread_header_leaves_its_members_unstated() {
    let mut body = crate::test_support::assembly_copy_body("Synthetic copy", 817, 923);
    body.truncate(body.len() - 12);
    let (bytes, map) = cluster_and_map(&[Object {
        id: 803,
        form: 0,
        flags: 0x2000,
        body,
    }]);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&["CLSID_JAssemblyCopyFeature"], &[])).unwrap();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut losses = Vec::new();
    let definition = cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "test"),
        7_u32,
    );
    super::assembly_copies(&cluster, &types, &definition, &mut ir, &mut losses);
    assert_eq!(
        ir.design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code.local_code() == "assembly.copy-header-unread")
            .count(),
        1
    );
}

#[test]
fn assembly_copy_definition_survives_without_part_navigator() {
    let (bytes, map) = cluster_and_map(&[Object {
        id: 803,
        form: 0,
        flags: 0x2000,
        body: crate::test_support::assembly_copy_body("Synthetic copy", 817, 923),
    }]);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&["CLSID_JAssemblyCopyFeature"], &[])).unwrap();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut losses = Vec::new();
    let definition = cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "test"),
        7_u32,
    );
    super::assembly_copies(&cluster, &types, &definition, &mut ir, &mut losses);
    assert_eq!(ir.design.features.len(), 1);
    assert_eq!(
        ir.design.features[0].name.as_deref(),
        Some("Synthetic copy")
    );
    assert_eq!(ir.design.scopes[0].definition, definition);
    assert!(matches!(
        ir.design.containers[0],
        cadmpeg_ir::design::container::Container::Unordered { .. }
    ));
    let cadmpeg_ir::design::feature::FeatureOperation::Native { native_options, .. } =
        &ir.design.features[0].definition.operation
    else {
        panic!("native copy");
    };
    assert_eq!(native_options.len(), 2);
    for (key, value) in [
        ("solidedge:copy-reference-object", 817),
        ("solidedge:mirror-plane-object", 923),
    ] {
        let key = cadmpeg_ir::design::names::CodecName::new(
            &cadmpeg_ir::codec_id!("solidedge"),
            key.strip_prefix("solidedge:").unwrap(),
        )
        .unwrap();
        assert_eq!(
            native_options.get(&key),
            Some(&cadmpeg_ir::design::options::NativeOption::Integer(
                cadmpeg_ir::design::dimension::Dimension::Literal(value)
            ))
        );
    }
}

#[test]
fn a_folder_crossing_an_earlier_folder_is_not_stated() {
    let part = |object, name: &str| Listed {
        object,
        kind: Kind::Function(Some(name.into())),
        suppressed: Some(false),
    };
    let folder = |object, members: &[u32]| Listed {
        object,
        kind: Kind::Folder(Some(members.to_vec())),
        suppressed: None,
    };
    let listed = [
        folder(20, &[10, 11]),
        part(10, "JMProtrusionFunction"),
        folder(21, &[11, 12]),
        part(11, "JMHoleFunction"),
        part(12, "JMRoundFunction"),
    ];
    let mut losses = Vec::new();
    let timeline =
        super::timeline(&listed, &std::collections::BTreeMap::new(), &mut losses).unwrap();
    assert_eq!(timeline.features.len(), 3);
    assert_eq!(
        timeline
            .folders
            .iter()
            .map(|folder| (folder.first, folder.last))
            .collect::<Vec<_>>(),
        vec![(0, 1)]
    );
    assert!(losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.folder-unread"));
}

#[test]
fn rollback_uses_decoded_object_order_across_unreadable_features() {
    let listed = [
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".into())),
            suppressed: Some(false),
        },
        Listed {
            object: 44,
            kind: Kind::Unreadable,
            suppressed: None,
        },
        Listed {
            object: 11,
            kind: Kind::Function(Some("JMHoleFunction".into())),
            suppressed: Some(false),
        },
    ];
    let timeline = super::timeline(&listed, &std::collections::BTreeMap::new(), &mut Vec::new())
        .expect("readable features form a timeline");
    assert_eq!(timeline.objects, vec![10, 11]);
    let positions = super::object_positions(&timeline.objects);
    let members = timeline.features.len();
    for (last, built) in [(10, 1), (44, 1), (11, 2)] {
        let mut losses = Vec::new();
        assert_eq!(
            super::members_through(last, &positions, &listed, members, &mut losses),
            Some(built)
        );
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code.local_code() == "feature.rollback-unread")
                .count(),
            usize::from(last == 44)
        );
    }
}

#[test]
fn group_carrier_reads_both_older_slots() {
    for at in [106, 107, 125] {
        let mut body = part_body("JMFastPatternFunction");
        let link = body.len() + 40;
        body.resize(link + 4, 0);
        let mut group = vec![0; at + 4 - 8];
        group[at - 8..at - 8 + 4].copy_from_slice(&7_u32.to_le_bytes());
        let objects = [
            Object {
                id: 7,
                form: 0,
                flags: 0,
                body,
            },
            Object {
                id: 400,
                form: 1,
                flags: 0,
                body: group,
            },
        ];
        let (bytes, map) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
        let types =
            TypeTable::parse(&type_table(&["PartObject", "GrouFeatureObject"], &[])).unwrap();
        let Navigator::Features { listed, .. } = navigator(&cluster, &types) else {
            panic!("expected carrier placement")
        };
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].object, 400);
        assert_eq!(listed[0].kind, Kind::Group);
    }
}

#[test]
fn predecessor_chain_reports_the_failed_rule() {
    for (links, reason) in [
        (vec![], "the cluster has no part functions"),
        (vec![(0, 0)], "a part uses the null object identifier"),
        (
            vec![(1, 99)],
            "a predecessor target is absent from the part chain",
        ),
        (vec![(1, 2), (2, 1)], "the predecessor chain has no root"),
        (vec![(1, 0), (2, 0)], "the chain has more than one root"),
        (
            vec![(1, 0), (2, 1), (3, 1)],
            "the predecessor chain branches",
        ),
        (
            vec![(1, 0), (2, 3), (3, 2)],
            "the predecessor chain has a disconnected cycle",
        ),
    ] {
        assert_eq!(
            super::ordered_chain(&links.into_iter().collect()),
            Err(reason)
        );
    }
}

fn single_nav(pairs: &[(u32, u32)], last: u32, tail: &[u8]) -> Vec<u8> {
    let mut entries: Vec<u32> = vec![1, 2, 3];
    entries.extend(pairs.iter().map(|&(_, id)| id));
    let mut body = navigator_body([1, 2, 3], &entries[3..]);
    let count_at = super::sections_offset(&[vec![0; 8], body.clone()].concat()).unwrap() - 8 + 4;
    let last_at = count_at + 8;
    body[last_at..last_at + 4].copy_from_slice(&last.to_le_bytes());
    let first_pair = count_at + 16;
    for (index, &(link, id)) in pairs.iter().enumerate() {
        let at = first_pair + (3 + index) * 8;
        body[at..at + 4].copy_from_slice(&link.to_le_bytes());
        body[at + 4..at + 8].copy_from_slice(&id.to_le_bytes());
    }
    body.extend_from_slice(tail);
    body
}

#[test]
fn single_section_link_one_region_profile_is_skipped_and_moves_rollback() {
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_SERegionProfile",
        "Nav",
    ];
    let base = || {
        vec![
            plane(1),
            plane(2),
            plane(3),
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: vec![0; 16],
            },
            Object {
                id: 12,
                form: 1,
                flags: 0,
                body: part_body("JMCutoutFunction"),
            },
        ]
    };
    let mut objects = base();
    objects.push(Object {
        id: 50,
        form: 3,
        flags: 0,
        body: single_nav(&[(0, 10), (1, 11)], 11, &[]),
    });
    with_cluster(&objects, &classes, |cluster, types| {
        let Navigator::Features {
            listed, sections, ..
        } = navigator(cluster, types)
        else {
            panic!("expected readable navigator");
        };
        assert_eq!(
            listed.iter().map(|e| e.object).collect::<Vec<_>>(),
            vec![10]
        );
        assert_eq!(sections.apart, vec![11]);
        assert_eq!(sections.built, Some(1));
    });

    let mut before_cutout = base();
    before_cutout.push(Object {
        id: 50,
        form: 3,
        flags: 0,
        body: single_nav(&[(0, 10), (1, 11), (0, 12)], 12, &[]),
    });
    with_cluster(&before_cutout, &classes, |cluster, types| {
        let Navigator::Features {
            listed, sections, ..
        } = navigator(cluster, types)
        else {
            panic!("expected readable navigator");
        };
        assert_eq!(
            listed.iter().map(|e| e.object).collect::<Vec<_>>(),
            vec![10, 12]
        );
        assert_eq!(sections.apart, vec![11]);
        assert_eq!(sections.built, None);
    });

    let mut bad_plane = base();
    let mut nav = single_nav(&[(0, 10)], 10, &[]);
    let first_pair = super::sections_offset(&[vec![0; 8], nav.clone()].concat()).unwrap() - 8 + 20;
    nav[first_pair..first_pair + 4].copy_from_slice(&1_u32.to_le_bytes());
    bad_plane.push(Object {
        id: 50,
        form: 3,
        flags: 0,
        body: nav,
    });
    with_cluster(&bad_plane, &classes, |cluster, types| {
        assert_eq!(navigator(cluster, types), Navigator::Unread);
    });
}

#[test]
fn single_section_link_one_direct_edit_stays_listed() {
    let classes = ["ReferencePlaneObject", "CLSID_JMPart", "Nav"];
    let objects = [
        plane(1),
        plane(2),
        plane(3),
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: part_body("SEDirectEditFeatureAssocFunc"),
        },
        Object {
            id: 50,
            form: 2,
            flags: 0,
            body: single_nav(&[(1, 10)], 10, &[]),
        },
    ];
    with_cluster(&objects, &classes, |cluster, types| {
        let Navigator::Features {
            listed, sections, ..
        } = navigator(cluster, types)
        else {
            panic!("expected readable navigator");
        };
        assert_eq!(listed.len(), 1);
        assert_eq!(
            listed[0].kind,
            Kind::Function(Some("SEDirectEditFeatureAssocFunc".into()))
        );
        assert!(sections.apart.is_empty());
        assert_eq!(sections.built, None);
    });
}

#[test]
fn single_section_link_one_other_class_stays_unread() {
    let classes = ["ReferencePlaneObject", "CLSID_JMPart", "Nav"];
    let objects = [
        plane(1),
        plane(2),
        plane(3),
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
        Object {
            id: 50,
            form: 2,
            flags: 0,
            body: single_nav(&[(1, 10)], 10, &[]),
        },
    ];
    with_cluster(&objects, &classes, |cluster, types| {
        assert_eq!(navigator(cluster, types), Navigator::Unread);
    });
}

#[test]
fn navigator_profile_set_tail_requires_matching_profile_set_object() {
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_JProfileSet",
        "Nav",
    ];
    let make = |tail: &[u8]| {
        vec![
            plane(1),
            plane(2),
            plane(3),
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 20,
                form: 2,
                flags: 0,
                body: vec![0; 16],
            },
            Object {
                id: 50,
                form: 3,
                flags: 0,
                body: single_nav(&[(0, 10)], 10, tail),
            },
        ]
    };
    let tail8 = [20_u32.to_le_bytes(), 20_u32.to_le_bytes()].concat();
    with_cluster(&make(&tail8), &classes, |cluster, types| {
        assert!(matches!(
            navigator(cluster, types),
            Navigator::Features {
                unread_tail: Some(8),
                ..
            }
        ));
    });
    let tail12 = [
        20_u32.to_le_bytes(),
        20_u32.to_le_bytes(),
        0x66_u32.to_le_bytes(),
    ]
    .concat();
    with_cluster(&make(&tail12), &classes, |cluster, types| {
        assert!(matches!(
            navigator(cluster, types),
            Navigator::Features {
                unread_tail: Some(12),
                ..
            }
        ));
    });
    for bad in [
        [20_u32.to_le_bytes(), 21_u32.to_le_bytes()].concat(),
        [0_u32.to_le_bytes(), 0_u32.to_le_bytes()].concat(),
        [10_u32.to_le_bytes(), 10_u32.to_le_bytes()].concat(),
    ] {
        with_cluster(&make(&bad), &classes, |cluster, types| {
            assert_eq!(navigator(cluster, types), Navigator::Unread);
        });
    }
}

#[test]
fn read_navigator_skips_invalid_candidate_and_falls_back_to_legacy_chain() {
    use crate::test_support::{
        cluster_and_map, cluster_table, decode, document, navigator_body_sections, type_table,
        NavigatorSection,
    };

    let bad_nav = navigator_body_sections(&[NavigatorSection {
        kind: 1,
        last: 10,
        entries: &[(0, 1), (0, 2), (0, 3), (1, 10)],
    }]);
    let good_nav = navigator_body([1, 2, 3], &[10]);
    let objects_next = [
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
            body: bad_nav.clone(),
        },
        Object {
            id: 5001,
            form: 1,
            flags: 0,
            body: good_nav,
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
    let (cluster, map) = cluster_and_map(&objects_next);
    let types = type_table(
        &[
            "CLSID_JMPart",
            "CLSID_JMFeatureNavigator",
            "ReferencePlaneObject",
        ],
        &[],
    );
    let next = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", types),
    ]));
    assert_eq!(next.ir().design.features.len(), 1);
    assert!(!next
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.storage-unread"));

    let mut legacy_part = part_body("JMProtrusionFunction");
    legacy_part.resize(legacy_part.len() + 60, 0);
    let objects_legacy = [
        Object {
            id: 10,
            form: 0,
            flags: 0,
            body: legacy_part,
        },
        Object {
            id: 5000,
            form: 1,
            flags: 0,
            body: bad_nav,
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
    let (cluster, map) = cluster_and_map(&objects_legacy);
    let types = type_table(
        &[
            "PartObject",
            "CLSID_JMFeatureNavigator",
            "ReferencePlaneObject",
        ],
        &[],
    );
    let legacy = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", types),
    ]));
    assert_eq!(legacy.ir().design.features.len(), 1);
    assert!(legacy
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.chain-assumed"));
    assert!(!legacy
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.storage-unread"));
}

#[test]
fn classes_without_readable_suppression_state_charge_suppression_unread() {
    for class in [
        "CLSID_JProfile",
        "ReferencePlaneObject",
        "CLSID_JMCoordinateSystem",
        "CLSID_JMConstruction",
    ] {
        let entry = [Listed {
            object: 11,
            kind: Kind::Other(class.to_owned()),
            suppressed: None,
        }];
        let mut losses = Vec::new();
        let built =
            super::timeline(&entry, &std::collections::BTreeMap::new(), &mut losses).unwrap();
        assert_eq!(built.features[0].suppressed, None);
        assert!(
            losses
                .iter()
                .any(|loss| loss.code.local_code() == "feature.suppression-unread"),
            "expected feature.suppression-unread for {class}"
        );
    }
}

#[test]
fn expand_hole_groups_advances_built_count_past_inserted_holes() {
    let classes = ["CLSID_JMGroup", "CLSID_JMPart"];
    let mut group_body = vec![0_u8; 48];
    group_body[32..36].copy_from_slice(&2_u32.to_le_bytes());
    for word in [36, 40, 44] {
        group_body[word..word + 4].copy_from_slice(&1_u32.to_le_bytes());
    }
    for (idx, name) in ["H0\0", "H1\0"].iter().enumerate() {
        let len = u32::try_from(name.len()).unwrap();
        group_body.extend_from_slice(&len.to_le_bytes());
        group_body.extend_from_slice(name.as_bytes());
        group_body.extend_from_slice(&1_u32.to_le_bytes());
        if idx == 0 {
            group_body.extend_from_slice(&1_u32.to_le_bytes());
        }
    }
    group_body.push(3);
    group_body.extend_from_slice(&2_u32.to_le_bytes());
    group_body.push(0);
    for hole_id in [20_u32, 21] {
        group_body.extend_from_slice(&hole_id.to_le_bytes());
        group_body.push(4);
        group_body.push(0);
    }
    let fn_name = b"JMUserDefinedPatternFunction\0";
    group_body.extend_from_slice(&u32::try_from(fn_name.len()).unwrap().to_le_bytes());
    group_body.extend_from_slice(fn_name);
    let hole_body = |prev: u32| {
        let mut body = part_body("JMHoleFunction");
        body.resize(body.len() + 44, 0);
        let at = body.len() - 4;
        body[at..at + 4].copy_from_slice(&prev.to_le_bytes());
        body
    };
    let objects = [
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
        Object {
            id: 15,
            form: 0,
            flags: 0,
            body: group_body,
        },
        Object {
            id: 20,
            form: 1,
            flags: 0,
            body: hole_body(10),
        },
        Object {
            id: 21,
            form: 1,
            flags: 0,
            body: hole_body(20),
        },
        Object {
            id: 30,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
    ];
    let listed = vec![
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 15,
            kind: Kind::Group,
            suppressed: Some(false),
        },
        Listed {
            object: 30,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
    ];
    with_cluster(&objects, &classes, |cluster, types| {
        let (_, built_all, expanded_all) =
            super::expand_hole_groups(cluster, types, 30, Some(3), listed.clone());
        assert_eq!(built_all, Some(5));
        assert_eq!(expanded_all.len(), 5);
        let (_, built_mid, expanded_mid) =
            super::expand_hole_groups(cluster, types, 30, Some(2), listed);
        assert_eq!(built_mid, Some(4));
        assert_eq!(expanded_mid.len(), 5);
    });
}

#[test]
fn sync_coorsys_owner_does_not_trigger_navigator_absent() {
    let classes = ["CLSID_JMPartOwner"];
    let mut sync_owner = vec![0_u8; 64];
    let name = b"SYNC_COORSYS\0";
    sync_owner[4..8].copy_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    sync_owner[8..8 + name.len()].copy_from_slice(name);
    with_cluster(
        &[Object {
            id: 10,
            form: 0,
            flags: 0x2000,
            body: sync_owner,
        }],
        &classes,
        |cluster, types| {
            assert!(!super::has_feature_objects(cluster, types));
        },
    );
    let mut part_owner = vec![0_u8; 64];
    let stream_name = b"STREAM0\0";
    part_owner[4..8].copy_from_slice(&u32::try_from(stream_name.len()).unwrap().to_le_bytes());
    part_owner[8..8 + stream_name.len()].copy_from_slice(stream_name);
    with_cluster(
        &[Object {
            id: 11,
            form: 0,
            flags: 0x2000,
            body: part_owner,
        }],
        &classes,
        |cluster, types| {
            assert!(super::has_feature_objects(cluster, types));
        },
    );
}

#[test]
fn multibody_boolean_rib_and_construction_functions_map_to_operation_families() {
    use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
    for (kind, expected) in [
        (
            Kind::Function(Some("JMMultibodyBooleanFunction".to_owned())),
            OperationFamily::Combine,
        ),
        (
            Kind::Function(Some("JMRibAssocFunction".to_owned())),
            OperationFamily::Rib,
        ),
        (
            Kind::Construction(Some("SEFaceOffsetAssocFunction".to_owned())),
            OperationFamily::Offset,
        ),
        (
            Kind::Construction(Some("JMCopySurfaceAssocFunc".to_owned())),
            OperationFamily::Extract,
        ),
        (
            Kind::Construction(Some("SEDerivedCurveAssocFunction".to_owned())),
            OperationFamily::Curve,
        ),
    ] {
        let (op, unmapped) = super::operation(&kind).unwrap();
        assert!(unmapped.is_none(), "expected family mapping for {kind:?}");
        assert!(matches!(op, FeatureOperation::Unresolved { family, .. } if family == expected));
    }
    for name in [
        "JMCopySurfaceAssocFunc",
        "SEFaceOffsetAssocFunction",
        "SEDerivedCurveAssocFunction",
    ] {
        let mut bytes = vec![0_u8; 32];
        let count = u32::try_from(name.len() + 1).unwrap();
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&[0_u8; 16]);
        let (parsed, end) = crate::feature_list::construction_function(&bytes).unwrap();
        assert_eq!(parsed, name);
        assert_eq!(end, 32 + 4 + name.len() + 1);
    }
}

#[test]
fn rollback_at_listed_folder_uses_folder_position() {
    let listed = [
        Listed {
            object: 10,
            kind: Kind::Folder(Some(vec![11, 12])),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 12,
            kind: Kind::Function(Some("JMCutoutFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 13,
            kind: Kind::Function(Some("JMRoundFunction".to_owned())),
            suppressed: Some(false),
        },
    ];
    let positions = std::collections::BTreeMap::from([(11, 0), (12, 1), (13, 2)]);
    let mut losses = Vec::new();
    let built = super::members_through(10, &positions, &listed, 3, &mut losses);
    assert_eq!(built, Some(2));
}

#[test]
fn a_navigator_entry_that_repeats_keeps_the_features_and_charges_one_loss() {
    let part = |id| Object {
        id,
        form: 1,
        flags: 0,
        body: part_body("JMCutoutFunction"),
    };
    let navigator = Object {
        id: 50,
        form: 2,
        flags: 0,
        body: navigator_body([1, 2, 3], &[10, 11, 10]),
    };
    let objects = [plane(1), plane(2), plane(3), part(10), part(11), navigator];
    let classes = ["ReferencePlaneObject", "CLSID_JMPart", "Nav"];
    let (cluster, map) = cluster_and_map(&objects);
    let result = crate::test_support::decode(crate::test_support::document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ]));
    let design = &result.ir().design;
    let ids: Vec<_> = design.features.iter().map(|feature| &feature.id).collect();
    assert_eq!(ids, [&super::feature_id(10), &super::feature_id(11)]);
    let unread = crate::test_support::messages(&result, "feature.storage-unread");
    assert_eq!(unread.len(), 1);
    assert!(unread[0].contains("0xa"));
}

#[test]
fn the_containers_of_an_assembly_leave_the_sole_feature_of_the_part_timeline() {
    use cadmpeg_ir::design::container::Container;
    let result =
        crate::test_support::decode(feature_document(&[Feature::Part("JMCutoutFunction")]));
    let mut ir = result.ir().clone();
    assert_eq!(crate::feature_list::sole_changing_feature(&ir), Some(0));
    let mut other = ir.design.containers[0].clone();
    let Container::Ordered {
        id,
        members,
        rollback,
        ..
    } = &mut other
    else {
        panic!("expected an ordered container");
    };
    *id = cadmpeg_ir::design::ids::ContainerId::mint("solidedge:test:container#1").unwrap();
    members.clear();
    *rollback = None;
    ir.design.containers.push(other);
    assert_eq!(crate::feature_list::sole_changing_feature(&ir), Some(0));
}
