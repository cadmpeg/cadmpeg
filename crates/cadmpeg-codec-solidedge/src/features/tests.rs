// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::design::feature::OperationFamily;

use super::{function_family, has_feature_objects, item_names, navigator, Kind, Listed, Navigator};
use crate::psm::{Cluster, SpaceMap, TypeTable};
use crate::test_support::{
    cluster_and_map, feature_document, names_stream, navigator_body, part_body, part_body_state,
    type_table, Feature, Object,
};

fn listed_of(features: &[Feature<'_>]) -> Vec<Listed> {
    match read(features) {
        Navigator::Features { listed, .. } => listed,
        other => panic!("expected features, found {other:?}"),
    }
}

/// The PSM streams of a document built by `feature_document`.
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

/// The result of `read` on the cluster that holds `objects`, with `classes`
/// as its type table.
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

/// The kinds that the navigator of such a cluster lists.
fn kinds_of(objects: &[Object], classes: &[&str]) -> Vec<Kind> {
    with_cluster(objects, classes, |cluster, types| {
        kinds(navigator(cluster, types))
    })
}

/// A reference plane object, as a part stores its principal planes.
fn plane(id: u32) -> Object {
    Object {
        id,
        form: 0,
        flags: 0,
        body: vec![0; 8],
    }
}

#[test]
fn navigator_with_no_feature_lists_none() {
    assert_eq!(
        read(&[]),
        Navigator::Features {
            last: 0,
            listed: Vec::new(),
            sections: super::SectionList::default(),
            unread_tail: None,
        }
    );
}

#[test]
fn navigator_with_one_feature_reads_its_function() {
    assert_eq!(
        read(&[Feature::Part("JMProtrusionFunction")]),
        Navigator::Features {
            last: 10,
            listed: vec![Listed {
                object: 10,
                kind: Kind::Function(Some("JMProtrusionFunction".into())),
                suppressed: Some(false),
            }],
            sections: super::SectionList {
                last: 10,
                objects: vec![10],
                ..super::SectionList::default()
            },
            unread_tail: None,
        }
    );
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

#[test]
fn feature_of_another_class_keeps_its_class_name() {
    assert_eq!(
        kinds(read(&[Feature::Other("CLSID_JMSketch")])),
        vec![Kind::Other("CLSID_JMSketch".into())]
    );
}

#[test]
fn folder_entry_reads_as_a_folder() {
    assert_eq!(
        kinds(read(&[
            Feature::Part("JMProtrusionFunction"),
            Feature::Other("CLSID_JMFeatureGroup"),
            Feature::Part("JMCutoutFunction"),
        ])),
        vec![
            Kind::Function(Some("JMProtrusionFunction".into())),
            Kind::Folder(Some(Vec::new())),
            Kind::Function(Some("JMCutoutFunction".into())),
        ]
    );
}

#[test]
fn function_names_map_to_families() {
    let table = [
        ("JMProtrusionFunction", OperationFamily::Extrude),
        ("JMCutoutFunction", OperationFamily::Extrude),
        ("JMRevolvedProtrusionFunction", OperationFamily::Revolve),
        ("JMRevolvedCutoutFunction", OperationFamily::Revolve),
        ("JMMultiSweepProtrusionFunction", OperationFamily::Sweep),
        ("JMMultiSweepCutoutFunction", OperationFamily::Sweep),
        ("JMLoftedProtrusionFunction", OperationFamily::Loft),
        ("JMLoftedCutoutFunction", OperationFamily::Loft),
        ("JMHelixProtrusionFunction", OperationFamily::HelicalSweep),
        ("JMHelixCutoutFunction", OperationFamily::HelicalSweep),
        ("JMHoleFunction", OperationFamily::Hole),
        ("JMRoundFunction", OperationFamily::Fillet),
        ("JMChamferFunction", OperationFamily::Chamfer),
        ("JMThinwallAssocFunctionNew", OperationFamily::Shell),
        ("JMBaseTabFunction", OperationFamily::SheetMetal),
        ("JMTabFunction", OperationFamily::SheetMetal),
        ("JMInsertBendFunction", OperationFamily::SheetMetal),
        ("JMFlangeFunction", OperationFamily::SheetMetal),
        ("JMMultiFlangeFunction", OperationFamily::SheetMetal),
        ("JMBaseContourFlangeFunction", OperationFamily::SheetMetal),
        ("JMHemAssocFunction", OperationFamily::SheetMetal),
        ("JMUnfoldFunction", OperationFamily::SheetMetal),
        ("JMRefoldFunction", OperationFamily::SheetMetal),
    ];
    for (name, family) in table {
        assert_eq!(function_family(name), Some(family), "{name}");
    }
    assert_eq!(function_family("JMOtherFunction"), None);
}

#[test]
fn unreadable_function_block_leaves_the_kind_unread() {
    // A function block whose name count runs past the object.
    let mut body = part_body("JMHoleFunction");
    let count_at = 132 - 8 + 4 + 6;
    body[count_at..count_at + 4].copy_from_slice(&900_u32.to_le_bytes());
    let classes = ["ReferencePlaneObject", "CLSID_JMPart", "Nav"];
    let objects = [
        plane(1),
        plane(2),
        plane(3),
        Object {
            id: 4,
            form: 1,
            flags: 0,
            body,
        },
        Object {
            id: 5,
            form: 2,
            flags: 0,
            body: navigator_body([1, 2, 3], &[4]),
        },
    ];
    assert_eq!(kinds_of(&objects, &classes), vec![Kind::Function(None)]);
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
    // The name differs at its grammar position: after the frame, the flag word,
    // the GUID, two lists of 2 and 1 identifiers, the 147-byte block and the
    // length word.
    // An object with the navigator GUID and another name is not a part
    // navigator.
    let name_at = 8 + 4 + 16 + (4 + 8) + (4 + 4) + 147 + 4;
    assert_eq!(damaged(|object| object[name_at] ^= 1), Navigator::Absent);
    // The entry list runs past the object.
    assert_eq!(
        damaged(|object| object.truncate(object.len() - 12)),
        Navigator::Unread
    );
    // An entry pair does not start with zero.
    let last = |object: &mut Vec<u8>| {
        let at = object.len() - 4 - 8;
        object[at] = 1;
    };
    assert_eq!(damaged(last), Navigator::Unread);
    // More than one word after the final word.
    assert_eq!(
        damaged(|object| object.extend_from_slice(&[0; 8])),
        Navigator::Unread
    );
    // One more word after the final word is admitted.
    assert!(matches!(
        damaged(|object| object.extend_from_slice(&[0; 4])),
        Navigator::Features { .. }
    ));
}

#[test]
fn final_word_value_does_not_change_the_listed_features() {
    // The final word is not a feature count: any value leaves the list as is.
    let plain = damaged(|_| {});
    for value in [0_u32, 2, 7, u32::MAX] {
        let changed = damaged(|object| {
            let at = object.len() - 4;
            object[at..].copy_from_slice(&value.to_le_bytes());
        });
        assert_eq!(changed, plain);
    }
}

#[test]
fn listed_object_the_cluster_lacks_reads_as_unreadable() {
    let classes = ["ReferencePlaneObject", "Nav"];
    let objects = [
        plane(1),
        plane(2),
        plane(3),
        Object {
            id: 5,
            form: 1,
            flags: 0,
            body: navigator_body([1, 2, 3], &[44]),
        },
    ];
    assert_eq!(kinds_of(&objects, &classes), vec![Kind::Unreadable]);
}

#[test]
fn document_without_navigator_is_absent() {
    let classes = ["ReferencePlaneObject", "CLSID_JMPart"];
    let objects = [
        plane(1),
        Object {
            id: 2,
            form: 1,
            flags: 0,
            body: part_body("JMHoleFunction"),
        },
    ];
    with_cluster(&objects, &classes, |cluster, types| {
        assert_eq!(navigator(cluster, types), Navigator::Absent);
        assert!(has_feature_objects(cluster, types));
        let none = TypeTable::parse(&type_table(&classes[..1], &[])).unwrap();
        assert!(!has_feature_objects(cluster, &none));
    });
}

#[test]
fn part_state_bit_0x10_states_suppression() {
    let states = [(0x10, true), (0x00, false), (0x02, false), (0x12, true)];
    for (state, suppressed) in states {
        let listed = listed_of(&[Feature::PartState("JMHoleFunction", state)]);
        assert_eq!(listed[0].suppressed, Some(suppressed), "{state:#x}");
    }
}

#[test]
fn group_states_no_suppression() {
    assert_eq!(listed_of(&[Feature::Group])[0].suppressed, None);
}

#[test]
fn group_suppressed_state_is_the_u32_at_object_offset_12() {
    let states = [(0, Some(false)), (1, Some(true)), (2, None), (0x10, None)];
    for (state, suppressed) in states {
        let listed = listed_of(&[Feature::GroupState(state)]);
        assert_eq!(listed[0].suppressed, suppressed, "{state:#x}");
    }
}

fn wanted(ids: &[u32]) -> std::collections::BTreeSet<u32> {
    ids.iter().copied().collect()
}

#[test]
fn item_names_reads_the_records_of_the_wanted_objects() {
    let stream = names_stream(&[(11, "Housing"), (12, "Hole 1"), (13, "Group 1")]);
    let names = item_names(&stream, &wanted(&[11, 13]));
    assert_eq!(names.len(), 2);
    assert_eq!(names[&11], "Housing");
    assert_eq!(names[&13], "Group 1");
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
fn item_names_ignores_a_name_without_its_zero_unit() {
    // The count claims three units; the last is not zero.
    let mut stream = 3_u32.to_le_bytes().to_vec();
    for unit in [0x41_u16, 0x42, 0x43] {
        stream.extend_from_slice(&unit.to_le_bytes());
    }
    stream.extend_from_slice(&11_u32.to_le_bytes());
    assert!(item_names(&stream, &wanted(&[11])).is_empty());
}

#[test]
fn item_names_ignores_a_name_with_a_control_unit_or_an_unwanted_identifier() {
    let mut stream = 3_u32.to_le_bytes().to_vec();
    for unit in [0x41_u16, 0x09, 0] {
        stream.extend_from_slice(&unit.to_le_bytes());
    }
    stream.extend_from_slice(&11_u32.to_le_bytes());
    stream.extend_from_slice(&names_stream(&[(12, "Other")]));
    assert!(item_names(&stream, &wanted(&[11])).is_empty());
}

#[test]
fn item_names_of_a_truncated_stream_is_empty() {
    let stream = names_stream(&[(11, "Housing")]);
    assert!(item_names(&stream[..stream.len() - 12], &wanted(&[11])).is_empty());
}

#[test]
fn navigator_reads_the_last_feature_identifier() {
    let (cluster, map, types) = streams(&crate::test_support::feature_document_last(
        &[Feature::Group, Feature::Group],
        Some(10),
    ));
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&cluster, &maps).unwrap();
    let found = navigator(&cluster, &TypeTable::parse(&types).unwrap());
    assert!(matches!(found, Navigator::Features { last: 10, .. }));
}

#[test]
fn folder_lists_its_members() {
    let listed = listed_of(&[Feature::Folder(&[11, 12]), Feature::Group, Feature::Group]);
    assert_eq!(listed[0].kind, Kind::Folder(Some(vec![11, 12])));
}

#[test]
fn folder_with_a_pair_marker_other_than_one_is_unread() {
    let listed = listed_of(&[Feature::FolderBadMarker(&[11]), Feature::Group]);
    assert_eq!(listed[0].kind, Kind::Folder(None));
}

#[test]
fn folder_count_beyond_its_bytes_is_unread() {
    // The count claims two pairs; one pair follows.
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
fn an_unreadable_listed_object_leaves_the_others_readable() {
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
            id: 11,
            form: 1,
            flags: 0,
            body: part_body("JMHoleFunction"),
        },
        Object {
            id: 5,
            form: 2,
            flags: 0,
            body: navigator_body([1, 2, 3], &[10, 44, 11]),
        },
    ];
    assert_eq!(
        kinds_of(&objects, &classes),
        vec![
            Kind::Function(Some("JMProtrusionFunction".into())),
            Kind::Unreadable,
            Kind::Function(Some("JMHoleFunction".into())),
        ]
    );
}

#[test]
fn the_timeline_states_the_readable_features_around_an_unreadable_one() {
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
    let mut losses = Vec::new();
    let timeline =
        super::timeline(&listed, &std::collections::BTreeMap::new(), &mut losses).unwrap();
    assert_eq!(timeline.features.len(), 2);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code.local_code(), "feature.storage-unread");
}

#[test]
fn assembly_copy_name_length_locates_links() {
    for name in ["Copy", "Synthetic mirror copy", "Copy \u{1f704}"] {
        let mut bytes = vec![0; 8];
        bytes.extend(crate::test_support::assembly_copy_body(name, 817, 923));
        assert_eq!(super::copy_header(&bytes), Some((name.into(), 817, 923)));
        bytes.pop();
        assert!(super::copy_header(&bytes).is_none());
    }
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
    use cadmpeg_ir::design::container::Rollback;
    use cadmpeg_ir::design::refs::Member;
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
    let members: Vec<_> = timeline
        .features
        .iter()
        .map(|feature| Member::Feature(feature.id.clone()))
        .collect();
    let positions = super::object_positions(&timeline.objects);
    for (last, expected, built) in [
        (10, Rollback::Before(members[1].clone()), vec![10]),
        (44, Rollback::Before(members[1].clone()), vec![10]),
        (11, Rollback::End, vec![10, 11]),
    ] {
        let mut losses = Vec::new();
        let found = super::rollback(last, &positions, &listed, &members, &mut losses)
            .expect("listed position states rollback");
        assert_eq!(found, expected);
        let end = match found {
            Rollback::Before(member) => members
                .iter()
                .position(|value| *value == member)
                .expect("rollback member"),
            Rollback::End => members.len(),
        };
        assert_eq!(&timeline.objects[..end], built);
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code.local_code() == "feature.rollback-unread")
                .count(),
            usize::from(last == 44)
        );
    }
}

fn timeline_members(count: u32) -> Vec<cadmpeg_ir::design::refs::Member> {
    (0..count)
        .map(|object| cadmpeg_ir::design::refs::Member::Feature(super::feature_id(object)))
        .collect()
}

#[test]
fn current_state_sits_at_the_rollback_position() {
    use cadmpeg_ir::design::container::Rollback;
    use cadmpeg_ir::design::refs::Position;
    let id = super::container_id();
    let members = timeline_members(3);
    assert_eq!(
        super::current_position(&id, Some(&Rollback::End), &members),
        Some(Position::After(members[2].clone()))
    );
    assert_eq!(
        super::current_position(&id, Some(&Rollback::Before(members[1].clone())), &members),
        Some(Position::After(members[0].clone()))
    );
    assert_eq!(
        super::current_position(&id, Some(&Rollback::Before(members[0].clone())), &members),
        Some(Position::Start(id.clone()))
    );
    assert_eq!(super::current_position(&id, None, &members), None);
}

/// The entries of the first section, base planes included.
fn listed_objects(entries: &super::Entries) -> Vec<u32> {
    let entries = &entries.sections[0].entries;
    entries.iter().map(|(_, object)| *object).collect()
}

#[test]
fn navigator_with_extended_tail_keeps_entry_order() {
    let mut bytes = vec![0; 8];
    bytes.extend_from_slice(&navigator_body([1, 2, 3], &[5, 4]));
    let original = super::entries(&bytes).unwrap();
    let mut one_word = bytes.clone();
    one_word.extend_from_slice(&0_u32.to_le_bytes());
    assert_eq!(
        listed_objects(&super::entries(&one_word).unwrap()),
        listed_objects(&original)
    );
    bytes.extend_from_slice(&[0x5a; 32]);
    let extended = super::entries(&bytes).unwrap();
    assert_eq!(extended.sections[0].last, original.sections[0].last);
    assert_eq!(extended.unread_tail, Some(32));
    assert_eq!(original.unread_tail, None);
    assert_eq!(listed_objects(&extended), [1, 2, 3, 5, 4]);
    bytes.push(0);
    assert!(super::entries(&bytes).is_none());
}

#[test]
fn older_navigator_class_is_unread_instead_of_absent() {
    let objects = [Object {
        id: 42,
        form: 0,
        flags: 0,
        body: vec![0; 216],
    }];
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&["Feature Navigator View"], &[])).unwrap();
    assert_eq!(navigator(&cluster, &types), Navigator::Unread);
}

#[test]
fn predecessor_chain_uses_links_instead_of_identifiers() {
    let links = [(90, 0), (7, 90), (31, 7)].into_iter().collect();
    assert_eq!(super::ordered_chain(&links).ok(), Some(vec![90, 7, 31]));
}

#[test]
fn predecessor_chain_rejects_incomplete_or_ambiguous_order() {
    for links in [
        vec![(9, 0), (7, 100)],
        vec![(9, 7), (7, 9)],
        vec![(9, 0), (7, 0)],
        vec![(9, 0), (7, 9), (8, 9)],
        vec![(9, 0), (7, 8), (8, 7)],
    ] {
        assert_eq!(
            super::ordered_chain(&links.into_iter().collect()).ok(),
            None
        );
    }
}

/// The navigator result of three older part objects in the chain 90, 7, 31.
/// Object 7 has the state word `state`; `last` is the owner's rollback word.
fn older_chain(state: u32, last: Option<u32>) -> Navigator {
    use crate::layout::{feature_predecessor, part_owner_rollback};
    let mut objects: Vec<Object> = [(7, 90), (31, 7), (90, 0)]
        .into_iter()
        .map(|(id, previous)| {
            let mut body = part_body_state("JMProtrusionFunction", if id == 7 { state } else { 0 });
            let at = body.len() + feature_predecessor::PREVIOUS;
            body.resize(at + 4, 0);
            body[at..at + 4].copy_from_slice(&u32::to_le_bytes(previous));
            Object {
                id,
                form: 0,
                flags: 0,
                body,
            }
        })
        .collect();
    if let Some(last) = last {
        let mut body = b"JMTransmigrateAssocFunction\0".to_vec();
        let start = body.len();
        body.resize(start + part_owner_rollback::LAST_FEATURE + 4, 0);
        for (offset, value) in [
            (part_owner_rollback::MARKER, 16),
            (part_owner_rollback::FLAGS, 0x8000_0000),
            (part_owner_rollback::LAST_FEATURE, last),
        ] {
            body[start + offset..start + offset + 4].copy_from_slice(&u32::to_le_bytes(value));
        }
        objects.push(Object {
            id: 200,
            form: 1,
            flags: 0,
            body,
        });
    }
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&["PartObject", "JMPartOwner"], &[])).unwrap();
    navigator(&cluster, &types)
}

#[test]
fn older_part_objects_use_the_predecessor_chain_and_state_suppression() {
    let Navigator::Features { listed, .. } = older_chain(0x10, None) else {
        panic!("expected chain order");
    };
    assert_eq!(
        listed
            .iter()
            .map(|entry| (entry.object, entry.suppressed))
            .collect::<Vec<_>>(),
        vec![(90, Some(false)), (7, Some(true)), (31, Some(false))]
    );
}

#[test]
fn part_owner_states_the_rollback_of_a_predecessor_chain() {
    for (stated, expected) in [(None, 0), (Some(0), 31), (Some(7), 7)] {
        let Navigator::Features { last, .. } = older_chain(0, stated) else {
            panic!("expected chain order");
        };
        assert_eq!(last, expected, "{stated:?}");
    }
}

#[test]
fn group_replaces_its_carrier_in_chain_order() {
    let links = [(90, 0), (7, 90), (31, 7)].into_iter().collect();
    let carriers = [(7, 400)].into_iter().collect();
    assert_eq!(
        super::placed_chain(&links, &carriers).ok(),
        Some(vec![90, 400, 31])
    );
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

/// The object of class `form` with the counted function name `function` and
/// the predecessor `previous`.
fn chained(id: u32, form: u16, function: &str, previous: u32) -> Object {
    let mut body = part_body(function);
    let at = body.len() + crate::layout::feature_predecessor::PREVIOUS;
    body.resize(at + 4, 0);
    body[at..at + 4].copy_from_slice(&previous.to_le_bytes());
    Object {
        id,
        form,
        flags: 0,
        body,
    }
}

const CONSTRUCTION_CHAIN_CLASSES: [&str; 3] =
    ["PartObject", "Construction object", "GrouFeatureObject"];

fn construction_chain(objects: &[Object]) -> Navigator {
    let (bytes, map) = cluster_and_map(objects);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&CONSTRUCTION_CHAIN_CLASSES, &[])).unwrap();
    navigator(&cluster, &types)
}

fn chain_objects(objects: &[Object]) -> Vec<u32> {
    let Navigator::Features { listed, .. } = construction_chain(objects) else {
        panic!("expected chain order");
    };
    listed.into_iter().map(|entry| entry.object).collect()
}

#[test]
fn predecessor_chain_passes_through_construction_objects() {
    let objects = [
        chained(7, 0, "JMHoleFunction", 31),
        chained(20, 1, "JMIntersectionCurveAssocFunc", 50),
        chained(31, 0, "JMMultiSweepProtrusionFunction", 20),
        chained(50, 1, "JMExtrudedSurfaceAssocFunc", 0),
    ];
    assert_eq!(chain_objects(&objects), vec![50, 20, 31, 7]);
}

#[test]
fn construction_object_can_stand_between_two_parts() {
    let objects = [
        chained(7, 0, "JMHoleFunction", 20),
        chained(20, 1, "JMExtrudedSurfaceAssocFunc", 31),
        chained(31, 0, "JMProtrusionFunction", 0),
    ];
    assert_eq!(chain_objects(&objects), vec![31, 20, 7]);
}

#[test]
fn construction_object_without_a_predecessor_slot_starts_the_chain() {
    let mut construction = chained(20, 1, "JMExtrudedSurfaceAssocFunc", 0);
    construction.body.pop();
    let objects = [
        chained(7, 0, "JMHoleFunction", 31),
        construction,
        chained(31, 0, "JMProtrusionFunction", 20),
    ];
    assert_eq!(chain_objects(&objects), vec![20, 31, 7]);
}

#[test]
fn two_equally_likely_orders_after_a_construction_object_stay_unread() {
    let objects = [
        chained(7, 0, "JMHoleFunction", 20),
        chained(20, 1, "JMExtrudedSurfaceAssocFunc", 0),
        chained(31, 0, "JMProtrusionFunction", 20),
    ];
    assert_eq!(construction_chain(&objects), Navigator::Absent);
}

#[test]
fn construction_objects_in_a_cycle_stay_unread() {
    let objects = [
        chained(7, 0, "JMHoleFunction", 20),
        chained(20, 1, "JMExtrudedSurfaceAssocFunc", 21),
        chained(21, 1, "JMExtrudedSurfaceAssocFunc", 20),
    ];
    assert_eq!(construction_chain(&objects), Navigator::Absent);
}

#[test]
fn predecessor_of_another_class_stays_unread() {
    let objects = [
        chained(7, 0, "JMHoleFunction", 20),
        chained(20, 2, "JMMirrorCopyFunction", 0),
    ];
    assert_eq!(construction_chain(&objects), Navigator::Absent);
}

/// Build a single-section navigator with explicit `(link, object_id)` pairs
/// after the three base planes, `last`, and trailing bytes after `final`.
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

    // A base plane entry with link=1 stays unread.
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
