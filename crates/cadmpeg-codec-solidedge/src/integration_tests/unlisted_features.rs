// SPDX-License-Identifier: Apache-2.0

use crate::test_support::decode;
use crate::test_support::messages;
use crate::test_support::{
    cluster_and_map, document, feature_document_streams, navigator_body, navigator_body_sections,
    part_body, role_partition, type_table, Feature, NavigatorSection, Object,
};

const ROLE: &str = "MONIKER/BODY_ID_ATTRIB";
const DESIGN: &str = "SE 7.0.0.1 Type86";
const CONSTRUCTION: &str = "SE 7.0.0.1 Type96";

fn chained(function: &str, previous: u32) -> Vec<u8> {
    let mut body = part_body(function);
    body.extend_from_slice(&[0; 40]);
    body.extend_from_slice(&previous.to_le_bytes());
    body
}

/// [`group_results`] for a group that stores the function name `function` and
/// the word `count` at offset 92.
fn named_group_results(function: &[u8], count: u32, seeds: u32, results: &[u32]) -> Vec<u8> {
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0,
        body,
    };
    let put = |body: &mut Vec<u8>, at: usize, value: u32| {
        body[at - 8..at - 4].copy_from_slice(&value.to_le_bytes());
    };
    let mut objects: Vec<_> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    let mut listed: Vec<u32> = (10..10 + seeds).collect();
    let mut group = vec![0; 300];
    put(&mut group, 92, count);
    for (index, &id) in listed.iter().enumerate() {
        let previous = if index == 0 { 0 } else { id - 1 };
        objects.push(object(id, 1, chained("JMCutoutFunction", previous)));
        put(&mut group, 96 + 4 * index, id);
    }
    let shift = 4 * usize::try_from(count).unwrap();
    put(&mut group, 106 + shift, 40);
    put(
        &mut group,
        232 + shift,
        u32::try_from(function.len()).unwrap(),
    );
    group[228 + shift..228 + shift + function.len()].copy_from_slice(function);
    objects.push(object(20, 2, group));
    listed.push(20);
    let mut entries = Vec::with_capacity(results.len());
    for ((&seed_id, copy_id), &previous) in listed.iter().zip(30_u32..).zip(results) {
        entries.push((seed_id, copy_id));
        objects.push(object(copy_id, 1, chained("JMCutoutFunction", previous)));
    }
    let named = crate::test_support::mirror_copy_list_body(&entries);
    objects.push(object(40, 2, named));
    objects.push(object(5000, 3, navigator_body([1, 2, 3], &listed)));
    let (cluster, map) = cluster_and_map(&objects);
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_JMGroup",
        "FeatureNavigatorObject",
    ];
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ])
}

#[test]
fn a_group_of_another_form_states_no_result_group() {
    let results = [10];
    for count in [0, 1] {
        for function in [
            &b"JMFastPatternFunction\0"[..],
            b"JMFastMirrorFunction\0",
            b"",
        ] {
            let result = decode(named_group_results(function, count, 1, &results));
            let found = messages(&result, "feature.unlisted");
            assert_eq!(found.len(), 1, "word {count} at offset 92");
            assert!(found[0].contains("1 CLSID_JMGroup, 1 JMCutoutFunction"));
        }
    }
}

fn named_list(entries: &[(u32, &str)]) -> Vec<u8> {
    let mut list = vec![3];
    list.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    list.resize(list.len() + entries.len().div_ceil(8), 0);
    for (id, name) in entries {
        list.extend_from_slice(&id.to_le_bytes());
        list.push(u8::try_from(4 * (name.len() + 1)).unwrap());
        list.extend_from_slice(name.as_bytes());
        list.push(0);
    }
    list
}

const SMART: &[u8] = b"JMSmartPatternFunction\0";

fn hole_group_doc(previous: &[u32]) -> Vec<u8> {
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0,
        body,
    };
    let counted = |body: &mut Vec<u8>, name: &[u8]| {
        body.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
        body.extend_from_slice(name);
    };
    let mut objects: Vec<_> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    objects.push(object(10, 1, chained("JMProtrusionFunction", 0)));
    let mut group = vec![0; 48];
    let count = u32::try_from(previous.len()).unwrap();
    group[32..36].copy_from_slice(&count.to_le_bytes());
    for word in [36, 40, 44] {
        group[word..word + 4].copy_from_slice(&1_u32.to_le_bytes());
    }
    for index in 0..previous.len() {
        counted(&mut group, format!("Feature{index}\0").as_bytes());
        if index + 1 < previous.len() {
            group.extend_from_slice(&1_u32.to_le_bytes());
            group.extend_from_slice(&1_u32.to_le_bytes());
        } else {
            group.extend_from_slice(&1_u32.to_le_bytes());
        }
    }
    let parts: Vec<(u32, &str)> = (100..).take(previous.len()).map(|id| (id, "")).collect();
    group.extend_from_slice(&named_list(&parts));
    group.extend_from_slice(&[0; 107]);
    counted(&mut group, b"JMUserDefinedPatternFunction\0");
    objects.push(object(20, 2, group));
    for (part, &before) in (100_u32..).zip(previous) {
        objects.push(object(part, 1, chained("JMHoleFunction", before)));
    }
    objects.push(object(5000, 3, navigator_body([1, 2, 3], &[10, 20])));
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_JMGroup",
        "FeatureNavigatorObject",
    ];
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ])
}

#[test]
fn chained_children_of_a_multi_hole_group_expand_as_a_folder_of_holes() {
    use cadmpeg_ir::design::container::Container;
    use cadmpeg_ir::design::feature::OperationFamily;
    let result = decode(hole_group_doc(&[10, 100]));
    assert!(messages(&result, "feature.unlisted").is_empty());
    assert!(messages(&result, "feature.pattern-unread").is_empty());
    let features = &result.ir().design.features;
    assert_eq!(features.len(), 3);
    assert_eq!(features[1].id, crate::feature_list::feature_id(100));
    assert_eq!(features[2].id, crate::feature_list::feature_id(101));
    assert_eq!(
        features[1].definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::unresolved(OperationFamily::Hole)
    );
    assert_eq!(
        features[2].definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::unresolved(OperationFamily::Hole)
    );
    let Container::Ordered { folders, .. } = &result.ir().design.containers[0] else {
        panic!("expected ordered timeline");
    };
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].first, 1);
    assert_eq!(folders[0].last, 2);

    let unchained = decode(hole_group_doc(&[10, 99]));
    let found = messages(&unchained, "feature.unlisted");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("(2 JMHoleFunction)"));
    let unread = messages(&unchained, "feature.pattern-unread");
    assert_eq!(unread.len(), 1);
    assert!(unread[0].contains("2 child JMHoleFunction"));
}

fn decode_smart_pattern_fixture(
    parts: &[(u32, &str, u32)],
    seeds: &[u32],
    result_names: &[&[u8]],
    result_ids: &[u32],
    listed: &[u32],
) -> cadmpeg_ir::DecodeResult {
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0,
        body,
    };
    let counted = |body: &mut Vec<u8>, name: &[u8]| {
        body.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
        body.extend_from_slice(name);
    };
    let mut objects: Vec<_> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    for &(id, func, prev) in parts {
        objects.push(object(id, 1, chained(func, prev)));
    }
    let mut group = vec![0; 48];
    group[32..36].copy_from_slice(&2_u32.to_le_bytes());
    group[36..40].copy_from_slice(&1_u32.to_le_bytes());
    group[40..44].copy_from_slice(&0_u32.to_le_bytes());
    group[44..48].copy_from_slice(&1_u32.to_le_bytes());
    counted(&mut group, b"OccR0C0\0");
    group.extend_from_slice(&1_u32.to_le_bytes());
    group.extend_from_slice(&1_u32.to_le_bytes());
    counted(&mut group, b"OccR1C0\0");
    group.extend_from_slice(&0_u32.to_le_bytes());
    group.extend_from_slice(&u32::try_from(seeds.len()).unwrap().to_le_bytes());
    for &seed in seeds {
        group.extend_from_slice(&seed.to_le_bytes());
    }
    group.extend_from_slice(&1_u32.to_le_bytes());
    group.extend_from_slice(&named_list(&[(200, "OccR1C0")]));
    group.extend_from_slice(&[0; 40]);
    counted(&mut group, SMART);
    objects.push(object(20, 2, group));

    let mut result_group = vec![0; 48];
    result_group[32..36].copy_from_slice(&u32::try_from(result_names.len()).unwrap().to_le_bytes());
    for word in [36, 40, 44] {
        result_group[word..word + 4].copy_from_slice(&1_u32.to_le_bytes());
    }
    for (idx, name) in result_names.iter().enumerate() {
        if idx > 0 {
            result_group.extend_from_slice(&1_u32.to_le_bytes());
        }
        counted(&mut result_group, name);
        result_group.extend_from_slice(&1_u32.to_le_bytes());
    }
    let entries: Vec<(u32, &str)> = result_ids.iter().map(|&id| (id, "")).collect();
    result_group.extend_from_slice(&named_list(&entries));
    objects.push(object(200, 2, result_group));
    objects.push(object(5000, 3, navigator_body([1, 2, 3], listed)));
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_JMGroup",
        "FeatureNavigatorObject",
    ];
    decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ]))
}

#[test]
fn multi_seed_smart_pattern_copies_are_not_omitted_features() {
    let result = decode_smart_pattern_fixture(
        &[
            (10, "JMProtrusionFunction", 0),
            (11, "JMCutoutFunction", 10),
            (100, "JMProtrusionFunction", 11),
            (101, "JMCutoutFunction", 100),
        ],
        &[10, 11],
        &[b"OccFor10\0", b"OccFor11\0"],
        &[100, 101],
        &[10, 11, 20],
    );
    assert!(messages(&result, "feature.unlisted").is_empty());
}

#[test]
fn consecutive_mirror_groups_chain_their_result_parts() {
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0,
        body,
    };
    let put = |body: &mut Vec<u8>, at: usize, value: u32| {
        body[at - 8..at - 4].copy_from_slice(&value.to_le_bytes());
    };
    let mirror = |seed: u32, copy_list: u32| {
        let mut body = vec![0; 300];
        put(&mut body, 92, 1);
        put(&mut body, 96, seed);
        put(&mut body, 110, copy_list);
        put(&mut body, 236, 21);
        body[232..253].copy_from_slice(b"JMMirrorCopyFunction\0");
        body
    };
    let copy_group =
        |seed: u32, part: u32| crate::test_support::mirror_copy_list_body(&[(seed, part)]);
    let mut objects: Vec<_> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    objects.push(object(10, 1, chained("JMCutoutFunction", 0)));
    objects.push(object(20, 2, mirror(10, 40)));
    objects.push(object(21, 2, mirror(10, 41)));
    objects.push(object(30, 1, chained("JMCutoutFunction", 10)));
    objects.push(object(31, 1, chained("JMCutoutFunction", 30)));
    objects.push(object(40, 2, copy_group(10, 30)));
    objects.push(object(41, 2, copy_group(10, 31)));
    objects.push(object(5000, 3, navigator_body([1, 2, 3], &[10, 20, 21])));
    let (cluster, map) = cluster_and_map(&objects);
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_JMGroup",
        "FeatureNavigatorObject",
    ];
    let result = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ]));
    assert!(messages(&result, "feature.unlisted").is_empty());
}

#[test]
fn mirror_copy_list_with_construction_and_part_is_not_unlisted() {
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0,
        body,
    };
    let put = |body: &mut Vec<u8>, at: usize, value: u32| {
        body[at - 8..at - 4].copy_from_slice(&value.to_le_bytes());
    };
    let mut mirror = vec![0; 320];
    put(&mut mirror, 92, 2);
    put(&mut mirror, 96, 10);
    put(&mut mirror, 100, 11);
    put(&mut mirror, 114, 40);
    put(&mut mirror, 240, 21);
    mirror[236..257].copy_from_slice(b"JMMirrorCopyFunction\0");
    let construction_chained = |name: &str, prev: u32| {
        let name = format!("{name}\0");
        let len = u32::try_from(name.len()).unwrap();
        let mut body = vec![0; 140 + name.len() + 48];
        body[128..132].copy_from_slice(&len.to_le_bytes());
        body[132..132 + name.len()].copy_from_slice(name.as_bytes());
        let prev_at = 132 + name.len() + 40;
        body[prev_at..prev_at + 4].copy_from_slice(&prev.to_le_bytes());
        body
    };
    let copy_group = crate::test_support::mirror_copy_list_body(&[(10, 30), (11, 31)]);
    let mut objects: Vec<_> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    objects.push(object(
        10,
        4,
        construction_chained("SEDerivedCurveAssocFunction", 0),
    ));
    objects.push(object(11, 1, chained("JMCutoutFunction", 0)));
    objects.push(object(20, 2, mirror));
    objects.push(object(
        30,
        4,
        construction_chained("SEPatternConstructionAssocFunc", 11),
    ));
    objects.push(object(31, 1, chained("JMCutoutFunction", 30)));
    objects.push(object(40, 2, copy_group));
    objects.push(object(5000, 3, navigator_body([1, 2, 3], &[10, 11, 20])));
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_JMGroup",
        "FeatureNavigatorObject",
        "CLSID_JMConstruction",
    ];
    let result = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ]));
    assert!(messages(&result, "feature.unlisted").is_empty());
}

#[test]
fn an_unowned_part_beside_a_smart_pattern_is_still_charged_unlisted() {
    let result = decode_smart_pattern_fixture(
        &[
            (10, "JMProtrusionFunction", 0),
            (30, "JMCutoutFunction", 0),
            (100, "JMProtrusionFunction", 10),
        ],
        &[10],
        &[b"Result 1\0"],
        &[100],
        &[10, 20],
    );
    let found = messages(&result, "feature.unlisted");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("(1 JMCutoutFunction)"));
    assert!(!found[0].contains("PROCEDURE"));
}

fn sectioned(sections: &[NavigatorSection<'_>], bodies: u32) -> Vec<u8> {
    let functions = [
        (10, "JMCutoutFunction"),
        (11, "JMRoundFunction"),
        (12, "SEDirectEditFeatureAssocFunc"),
        (13, "JMSimplifiedBaseFeatureAssocCFunction"),
        (20, "JMSimplifiedBaseFeatureAssocCFunction"),
        (21, "JMSyncFlatFeatureAssocFunction"),
    ];
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0,
        body,
    };
    let mut objects: Vec<_> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    let mut owner = vec![0; 40];
    owner[25..29].copy_from_slice(&bodies.to_le_bytes());
    objects.push(object(7, 3, owner));
    objects.extend(functions.map(|(id, function)| object(id, 1, part_body(function))));
    objects.push(object(5000, 2, navigator_body_sections(sections)));
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "FeatureNavigatorObject",
        "CLSID_JMPartOwner",
    ];
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ])
}

const ORDERED: NavigatorSection<'_> = NavigatorSection {
    kind: 1,
    last: 11,
    entries: &[(1, 13), (0, 10), (0, 11)],
};
const SYNCHRONOUS: NavigatorSection<'_> = NavigatorSection {
    kind: 2,
    last: 12,
    entries: &[(0, 1), (0, 2), (0, 3), (0, 12)],
};
const FLAT: NavigatorSection<'_> = NavigatorSection {
    kind: 0,
    last: 21,
    entries: &[(1, 20), (0, 21)],
};

fn timeline(
    result: &cadmpeg_ir::codec::DecodeResult,
) -> (
    &[cadmpeg_ir::design::refs::Member],
    Option<&cadmpeg_ir::design::container::Rollback>,
) {
    let cadmpeg_ir::design::container::Container::Ordered {
        members, rollback, ..
    } = &result.ir().design.containers[0]
    else {
        panic!("the timeline is an ordered container");
    };
    (members, rollback.as_ref())
}

fn feature(object: u32) -> cadmpeg_ir::design::refs::Member {
    cadmpeg_ir::design::refs::Member::Feature(crate::feature_list::feature_id(object))
}

#[test]
fn navigator_sections_state_one_timeline_in_build_order() {
    use cadmpeg_ir::design::container::Rollback;
    for sections in [[ORDERED, SYNCHRONOUS, FLAT], [SYNCHRONOUS, ORDERED, FLAT]] {
        for (bodies, expected, empty) in [
            (0, vec![feature(10), feature(11)], 1),
            (1, vec![feature(12), feature(10), feature(11)], 0),
        ] {
            let result = decode(sectioned(&sections, bodies));
            assert_eq!(
                timeline(&result),
                (expected.as_slice(), Some(&Rollback::End))
            );
            for (code, count) in [
                ("feature.synchronous-empty-assumed", empty),
                ("feature.flat-section-unread", 1),
                ("feature.unlisted", 0),
                ("feature.storage-unread", 0),
                ("feature.navigator-tail-unread", 0),
            ] {
                assert_eq!(messages(&result, code).len(), count, "{code}");
            }
        }
    }
}

#[test]
fn an_unknown_or_repeated_section_kind_leaves_the_navigator_unread() {
    let unknown = NavigatorSection { kind: 3, ..ORDERED };
    let repeated = NavigatorSection { kind: 1, ..FLAT };
    for sections in [
        [unknown, SYNCHRONOUS, FLAT],
        [ORDERED, SYNCHRONOUS, repeated],
    ] {
        let result = decode(sectioned(&sections, 0));
        assert!(result.ir().design.features.is_empty());
        assert_eq!(messages(&result, "feature.storage-unread").len(), 1);
    }
}

#[test]
fn a_design_body_without_a_creating_feature_is_charged() {
    let code = "feature.body-source-unread";
    let cases: [(&[Feature<'_>], &str, usize); 6] = [
        (&[], DESIGN, 1),
        (&[Feature::Other("CLSID_JProfile")], DESIGN, 1),
        (
            &[Feature::PartState("JMProtrusionFunction", 0x10)],
            DESIGN,
            1,
        ),
        (&[Feature::Part("JMProtrusionFunction")], DESIGN, 0),
        (&[Feature::Part("JMMysteryFunction")], DESIGN, 0),
        (&[], CONSTRUCTION, 0),
    ];
    for (features, role, expected) in cases {
        let partition = ("PARASOLID/STREAM0.P_B", role_partition(ROLE, role));
        let result = decode(feature_document_streams(features, None, &[], &[partition]));
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        assert_eq!(messages(&result, code).len(), expected, "{role}");
    }
    let sketches = decode(feature_document_streams(
        &[Feature::Other("CLSID_JProfile")],
        None,
        &[],
        &[],
    ));
    assert!(messages(&sketches, code).is_empty());
}

#[test]
fn partitions_that_are_not_primary_are_charged() {
    let code = "partition.other-unread";
    let partition = |name| (name, role_partition(ROLE, DESIGN));
    let primary = decode(feature_document_streams(
        &[],
        None,
        &[],
        &[partition("PARASOLID/STREAM0.P_B")],
    ));
    assert!(messages(&primary, code).is_empty());

    let result = decode(feature_document_streams(
        &[],
        None,
        &[],
        &[
            partition("PARASOLID/STREAM0.P_B"),
            partition("PARASOLID/SKETCH.P_B"),
            partition("PARASOLID/STREAM0FLAT1.P_B"),
        ],
    ));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let found = messages(&result, code);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("PARASOLID/SKETCH.P_B"));
    assert!(found[0].contains("sketch-curve cache"));
    assert!(found[0].contains("PARASOLID/STREAM0FLAT1.P_B"));
    assert!(found[0].contains("flat-pattern body state"));

    let with_roles = decode(feature_document_streams(
        &[],
        None,
        &[],
        &[
            partition("PARASOLID/STREAM0.P_B"),
            partition("PARASOLID/STREAM0S2.P_B"),
            partition("PARASOLID/REFERENCE.P_B"),
            partition("PARASOLID/SVSKETCH.P_B"),
        ],
    ));
    let role_notes = messages(&with_roles, code);
    assert_eq!(role_notes.len(), 1);
    assert!(role_notes[0].contains("simplified body state"));
    assert!(role_notes[0].contains("reference body"));
    assert!(role_notes[0].contains("section-view sketch wire body"));

    let profile_doc =
        |list_class: u16, member_class: u16, members: &[crate::test_support::Member2d]| {
            use crate::test_support::{
                cluster_and_map, cluster_table, document, navigator_body, profile_group,
                type_table, Object, ProfileFrame, SKETCH_CLASSES,
            };
            let frame = ProfileFrame {
                origin: [0.0, 0.0, 0.0],
                normal: [0.0, 0.0, 1.0],
                x_axis: [1.0, 0.0, 0.0],
            };
            let mut objects = profile_group(100, &frame, 1, 200, members);
            objects
                .iter_mut()
                .find(|object| object.id == 102)
                .unwrap()
                .form = list_class;
            objects
                .iter_mut()
                .find(|object| object.id == 200)
                .unwrap()
                .form = member_class;
            objects.push(Object {
                id: 1,
                form: 0,
                flags: 0,
                body: vec![0; 8],
            });
            objects.push(Object {
                id: 5000,
                form: 4,
                flags: 0,
                body: navigator_body([1, 2, 3], &[101]),
            });
            objects.sort_by_key(|object| object.id);
            let (cluster, map) = cluster_and_map(&objects);
            document(&[
                ("PSMcluster0", cluster),
                ("PSMspacemap/0x00000000", map),
                ("PSMclustertable", cluster_table(&[0])),
                ("PSMtypetable", type_table(&SKETCH_CLASSES, &[])),
                partition("PARASOLID/STREAM0.P_B"),
                partition("PARASOLID/SKETCH.P_B"),
                partition("PARASOLID/DESIGNREGIONS.P_B"),
            ])
        };
    let line = crate::test_support::Member2d::Line([0.0, 0.0, 0.01, 0.0]);
    let covered = decode(profile_doc(7, 8, &[line]));
    assert_eq!(covered.ir().design.sketches.len(), 1);
    assert!(messages(&covered, code).is_empty());

    let incomplete = decode(profile_doc(8, 8, &[line]));
    assert!(incomplete.ir().design.sketches.is_empty());
    let incomplete_notes = messages(&incomplete, code);
    assert_eq!(incomplete_notes.len(), 1);
    assert!(incomplete_notes[0].contains("PARASOLID/SKETCH.P_B"));
    assert!(incomplete_notes[0].contains("PARASOLID/DESIGNREGIONS.P_B"));
    assert!(incomplete_notes[0].contains("planar region cache"));
}

#[test]
fn a_section_view_owner_holds_the_parts_of_its_own_entries() {
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0,
        body,
    };
    let unlisted = |entry: [u32; 4]| {
        let mut owner = vec![0; 48];
        owner[12..16].copy_from_slice(&19_u32.to_le_bytes());
        owner[16..34].copy_from_slice(b"SECTIONVIEWMANAGER");
        owner[44..48].copy_from_slice(&1_u32.to_le_bytes());
        owner.push(0);
        owner.extend(entry.into_iter().flat_map(u32::to_le_bytes));
        let mut objects: Vec<_> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
        objects.push(object(10, 1, part_body("JMCutoutFunction")));
        objects.push(object(30, 1, part_body("JMCutoutFunction")));
        objects.push(object(40, 3, owner[8..].to_vec()));
        objects.push(object(5000, 2, navigator_body([1, 2, 3], &[10])));
        let (cluster, map) = cluster_and_map(&objects);
        let classes = [
            "ReferencePlaneObject",
            "CLSID_JMPart",
            "FeatureNavigatorObject",
            "CLSID_JMPartOwner",
        ];
        let result = decode(document(&[
            ("PSMcluster0", cluster),
            ("PSMspacemap/0x00000000", map),
            ("PSMclustertable", crate::test_support::cluster_table(&[0])),
            ("PSMtypetable", type_table(&classes, &[])),
        ]));
        messages(&result, "feature.unlisted").len()
    };
    assert_eq!(unlisted([30, 0, 40, 30]), 0);
    assert_eq!(unlisted([30, 0, 41, 30]), 1);
    assert_eq!(unlisted([30, 0, 40, 31]), 1);
}
