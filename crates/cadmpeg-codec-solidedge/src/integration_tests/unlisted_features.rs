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

/// A document that stores one part function, one group and one mirror carrier
/// that the group names, with a navigator that lists `listed`.
fn stored_parts(listed: &[u32]) -> Vec<u8> {
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_JMGroup",
        "FeatureNavigatorObject",
    ];
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0,
        body,
    };
    let mut group = vec![0; 120];
    // The carrier identifier stands at group offset 106, after the 8-byte frame.
    group[98..102].copy_from_slice(&12_u32.to_le_bytes());
    let mut objects: Vec<_> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    objects.push(object(10, 1, part_body("JMProtrusionFunction")));
    objects.push(object(11, 2, group));
    objects.push(object(12, 1, part_body("JMMirrorCopyFunction")));
    objects.push(object(5000, 3, navigator_body([1, 2, 3], listed)));
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ])
}

#[test]
fn feature_objects_outside_the_list_are_charged() {
    let empty = decode(stored_parts(&[]));
    assert!(empty.ir().design.features.is_empty());
    let found = messages(&empty, "feature.unlisted");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("1 CLSID_JMGroup, 1 JMMirrorCopyFunction, 1 JMProtrusionFunction"));

    let partial = decode(stored_parts(&[10]));
    assert_eq!(partial.ir().design.features.len(), 1);
    let found = messages(&partial, "feature.unlisted");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("(1 CLSID_JMGroup, 1 JMMirrorCopyFunction)"));

    let complete = decode(stored_parts(&[10, 11]));
    assert!(messages(&complete, "feature.unlisted").is_empty());
}

/// A part of `function` whose predecessor slot names `previous`.
fn chained(function: &str, previous: u32) -> Vec<u8> {
    let mut body = part_body(function);
    body.extend_from_slice(&[0; 40]);
    body.extend_from_slice(&previous.to_le_bytes());
    body
}

/// A document whose listed mirror group of `seeds` cutouts names a result
/// group. The copy list names one part for each entry of `results`: the
/// object offset of the identifier and the predecessor of the part.
fn group_results(seeds: u32, results: &[(usize, u32)]) -> Vec<u8> {
    named_group_results(b"JMMirrorCopyFunction\0", seeds, seeds, results)
}

/// [`group_results`] for a group that stores the function name `function` and
/// the word `count` at offset 92.
fn named_group_results(
    function: &[u8],
    count: u32,
    seeds: u32,
    results: &[(usize, u32)],
) -> Vec<u8> {
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0,
        body,
    };
    // The frame takes the first 8 bytes of each object.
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
    let mut named = vec![0; 260];
    for (id, &(at, previous)) in (30..).zip(results) {
        put(&mut named, at, id);
        objects.push(object(id, 1, chained("JMCutoutFunction", previous)));
    }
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
fn the_results_of_a_listed_group_are_not_omitted_features() {
    let cases: [(u32, &[(usize, u32)]); 3] = [
        (1, &[(80, 10)]),
        (2, &[(102, 11), (117, 30)]),
        (3, &[(155, 31), (140, 12), (125, 30)]),
    ];
    for (seeds, results) in cases {
        let result = decode(group_results(seeds, results));
        assert_eq!(
            result.ir().design.features.len(),
            usize::try_from(seeds).unwrap() + 1
        );
        assert!(
            messages(&result, "feature.unlisted").is_empty(),
            "{seeds} seeds"
        );
    }
    // A named part that follows no seed or result stays an omitted feature.
    let result = decode(group_results(1, &[(80, 10), (200, 99)]));
    let found = messages(&result, "feature.unlisted");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("(1 JMCutoutFunction)"));
}

#[test]
fn a_group_of_another_form_states_no_result_group() {
    let results = [(80, 10)];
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

/// A list of form 3 of the objects `entries`, each with its name.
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

/// A document whose listed smart pattern group 20 patterns the listed cutout
/// 10. The part `100 + k` of the result group `200 + k` follows the object
/// `previous[k]`. The listed hole 11 follows the last part.
fn smart_pattern(function: &[u8], previous: &[u32]) -> Vec<u8> {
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
    let names: Vec<String> = (0..=previous.len()).map(|k| format!("OccR{k}C0")).collect();
    let mut objects: Vec<_> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    objects.push(object(10, 1, chained("JMCutoutFunction", 0)));
    // The frame takes the first 8 bytes of each object.
    let mut group = vec![0; 48];
    group[32..36].copy_from_slice(&u32::try_from(names.len()).unwrap().to_le_bytes());
    group[36..40].copy_from_slice(&1_u32.to_le_bytes());
    group[40..44].copy_from_slice(&0_u32.to_le_bytes());
    group[44..48].copy_from_slice(&1_u32.to_le_bytes());
    for (index, name) in names.iter().enumerate() {
        counted(&mut group, format!("{name}\0").as_bytes());
        if index + 1 < names.len() {
            group.extend_from_slice(&1_u32.to_le_bytes());
            group.extend_from_slice(&1_u32.to_le_bytes());
        } else {
            group.extend_from_slice(&0_u32.to_le_bytes());
        }
    }
    group.extend_from_slice(&1_u32.to_le_bytes());
    group.extend_from_slice(&10_u32.to_le_bytes());
    group.extend_from_slice(&1_u32.to_le_bytes());
    let results: Vec<(u32, &str)> = (200..)
        .zip(names.iter().skip(1).map(String::as_str))
        .collect();
    group.extend_from_slice(&named_list(&results));
    group.extend_from_slice(&[0; 40]);
    counted(&mut group, function);
    objects.push(object(20, 2, group));
    for (part, &before) in (100_u32..).zip(previous) {
        objects.push(object(part, 1, chained("JMCutoutFunction", before)));
        let mut result = vec![0; 48];
        result[32..36].copy_from_slice(&1_u32.to_le_bytes());
        result[36..40].copy_from_slice(&1_u32.to_le_bytes());
        result[40..44].copy_from_slice(&1_u32.to_le_bytes());
        result[44..48].copy_from_slice(&1_u32.to_le_bytes());
        counted(&mut result, b"Result 1\0");
        result.extend_from_slice(&1_u32.to_le_bytes());
        result.extend_from_slice(&named_list(&[(part, "")]));
        objects.push(object(part + 100, 2, result));
    }
    let last = 99 + u32::try_from(previous.len()).unwrap();
    objects.push(object(11, 1, chained("JMHoleFunction", last)));
    objects.push(object(5000, 3, navigator_body([1, 2, 3], &[10, 20, 11])));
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

const SMART: &[u8] = b"JMSmartPatternFunction\0";

#[test]
fn the_copies_of_a_smart_pattern_are_not_omitted_features() {
    // Eleven copies have names of two lengths and two bitmap bytes.
    let eleven: Vec<u32> = std::iter::once(10).chain(100..110).collect();
    for previous in [&[10][..], &[10, 100], &[101, 10], &eleven[..]] {
        let result = decode(smart_pattern(SMART, previous));
        assert_eq!(result.ir().design.features.len(), 3);
        assert!(
            messages(&result, "feature.unlisted").is_empty(),
            "{previous:?}"
        );
    }
}

#[test]
fn a_smart_pattern_with_a_part_outside_its_chain_states_no_copies() {
    let result = decode(smart_pattern(SMART, &[10, 99]));
    let found = messages(&result, "feature.unlisted");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("(2 CLSID_JMGroup, 2 JMCutoutFunction)"));

    let result = decode(smart_pattern(b"JMOtherPatternFunction\0", &[10]));
    let found = messages(&result, "feature.unlisted");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("(1 CLSID_JMGroup, 1 JMCutoutFunction)"));
}

/// A document with a listed multi-hole `JMUserDefinedPatternFunction` group
/// whose `JMHoleFunction` parts follow `previous`.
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
    assert_eq!(features[1].id, crate::features::feature_id(100));
    assert_eq!(features[2].id, crate::features::feature_id(101));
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

#[test]
fn multi_seed_smart_pattern_copies_are_not_omitted_features() {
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
    objects.push(object(11, 1, chained("JMCutoutFunction", 10)));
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
    group.extend_from_slice(&2_u32.to_le_bytes());
    group.extend_from_slice(&10_u32.to_le_bytes());
    group.extend_from_slice(&11_u32.to_le_bytes());
    group.extend_from_slice(&1_u32.to_le_bytes());
    group.extend_from_slice(&named_list(&[(200, "OccR1C0")]));
    group.extend_from_slice(&[0; 40]);
    counted(&mut group, SMART);
    objects.push(object(20, 2, group));

    let mut result_group = vec![0; 48];
    result_group[32..36].copy_from_slice(&2_u32.to_le_bytes());
    for word in [36, 40, 44] {
        result_group[word..word + 4].copy_from_slice(&1_u32.to_le_bytes());
    }
    counted(&mut result_group, b"OccFor10\0");
    result_group.extend_from_slice(&1_u32.to_le_bytes());
    result_group.extend_from_slice(&1_u32.to_le_bytes());
    counted(&mut result_group, b"OccFor11\0");
    result_group.extend_from_slice(&1_u32.to_le_bytes());
    result_group.extend_from_slice(&named_list(&[(100, ""), (101, "")]));
    objects.push(object(200, 2, result_group));
    objects.push(object(100, 1, chained("JMProtrusionFunction", 11)));
    objects.push(object(101, 1, chained("JMCutoutFunction", 100)));
    objects.push(object(5000, 3, navigator_body([1, 2, 3], &[10, 11, 20])));
    objects.sort_by_key(|object| object.id);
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
fn a_procedure_owner_is_noted_when_charging_unlisted_objects() {
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0,
        body,
    };
    let mut objects: Vec<_> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    objects.push(object(10, 1, part_body("JMProtrusionFunction")));
    objects.push(object(30, 1, part_body("JMThreadFunction")));
    let mut owner = vec![0; 55];
    owner[4..8].copy_from_slice(&10_u32.to_le_bytes());
    owner[8..18].copy_from_slice(b"PROCEDURE\0");
    owner[50] = 3;
    owner[51..55].copy_from_slice(&1_u32.to_le_bytes());
    owner.push(0);
    for word in [30_u32, 0x0102_042c, 50, 30] {
        owner.extend_from_slice(&word.to_le_bytes());
    }
    objects.push(object(50, 2, owner));
    objects.push(object(5000, 3, navigator_body([1, 2, 3], &[10])));
    let (cluster, map) = cluster_and_map(&objects);
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_JMPartOwner",
        "FeatureNavigatorObject",
    ];
    let result = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ]));
    let found = messages(&result, "feature.unlisted");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("1 JMThreadFunction"));
    assert!(found[0].contains("1 object(s) are held by a PROCEDURE part owner"));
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
    let copy_group = |part: u32| {
        let mut body = vec![0; 120];
        put(&mut body, 80, part);
        body
    };
    let mut objects: Vec<_> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    objects.push(object(10, 1, chained("JMCutoutFunction", 0)));
    objects.push(object(20, 2, mirror(10, 40)));
    objects.push(object(21, 2, mirror(10, 41)));
    objects.push(object(30, 1, chained("JMCutoutFunction", 10)));
    objects.push(object(31, 1, chained("JMCutoutFunction", 30)));
    objects.push(object(40, 2, copy_group(30)));
    objects.push(object(41, 2, copy_group(31)));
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
fn an_unowned_part_beside_a_smart_pattern_is_still_charged_unlisted() {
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
    objects.push(object(30, 1, chained("JMCutoutFunction", 0)));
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
    group.extend_from_slice(&1_u32.to_le_bytes());
    group.extend_from_slice(&10_u32.to_le_bytes());
    group.extend_from_slice(&1_u32.to_le_bytes());
    group.extend_from_slice(&named_list(&[(200, "OccR1C0")]));
    group.extend_from_slice(&[0; 40]);
    counted(&mut group, SMART);
    objects.push(object(20, 2, group));

    let mut result_group = vec![0; 48];
    result_group[32..36].copy_from_slice(&1_u32.to_le_bytes());
    for word in [36, 40, 44] {
        result_group[word..word + 4].copy_from_slice(&1_u32.to_le_bytes());
    }
    counted(&mut result_group, b"Result 1\0");
    result_group.extend_from_slice(&1_u32.to_le_bytes());
    result_group.extend_from_slice(&named_list(&[(100, "")]));
    objects.push(object(200, 2, result_group));
    objects.push(object(100, 1, chained("JMProtrusionFunction", 10)));
    objects.push(object(5000, 3, navigator_body([1, 2, 3], &[10, 20])));
    objects.sort_by_key(|object| object.id);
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
    let found = messages(&result, "feature.unlisted");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("(1 JMCutoutFunction)"));
    assert!(!found[0].contains("PROCEDURE"));
}

/// A document with one listed feature and a part owner of the name `name` that
/// holds the parts `held`, which have no function name.
fn named_owner(name: &[u8], held: &[u32]) -> Vec<u8> {
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0,
        body,
    };
    let mut objects: Vec<_> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    objects.push(object(10, 1, part_body("JMProtrusionFunction")));
    // The frame takes the first 8 bytes of the object.
    let mut owner = vec![0; 4];
    owner.extend_from_slice(&u32::try_from(name.len() + 1).unwrap().to_le_bytes());
    owner.extend_from_slice(name);
    owner.extend_from_slice(&[0; 10]);
    owner.extend_from_slice(&u32::try_from(held.len()).unwrap().to_le_bytes());
    owner.resize(owner.len() + held.len().div_ceil(8), 0);
    for id in held {
        for word in [*id, 0x0102_042c, 50, *id] {
            owner.extend_from_slice(&word.to_le_bytes());
        }
        objects.push(object(*id, 1, vec![0; 278]));
    }
    objects.push(object(50, 2, owner));
    objects.push(object(5000, 3, navigator_body([1, 2, 3], &[10])));
    let (cluster, map) = cluster_and_map(&objects);
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_JMPartOwner",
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
fn a_section_view_is_not_an_omitted_feature() {
    for held in [&[30][..], &[30, 31]] {
        let result = decode(named_owner(b"SECTIONVIEWMANAGER", held));
        assert_eq!(result.ir().design.features.len(), 1);
        assert!(messages(&result, "feature.unlisted").is_empty());
    }
    let result = decode(named_owner(b"SECTIONVIEWMANAGES", &[30]));
    let found = messages(&result, "feature.unlisted");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("(1 CLSID_JMPart)"));
}

/// A document with a solver navigator of `sections`, the owner of the
/// synchronous section having `bodies` body entries.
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
    // The entry count stands at owner offset 33, after the 8-byte frame.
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

/// The timeline members and the rollback position of a decoded document.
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
    cadmpeg_ir::design::refs::Member::Feature(crate::features::feature_id(object))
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
fn the_ordered_section_states_the_rollback_position() {
    use cadmpeg_ir::design::container::Rollback;
    let ordered = NavigatorSection {
        last: 10,
        ..ORDERED
    };
    let result = decode(sectioned(&[ordered, SYNCHRONOUS, FLAT], 0));
    let (_, rollback) = timeline(&result);
    assert_eq!(rollback, Some(&Rollback::Before(feature(11))));
}

#[test]
fn a_rollback_at_a_section_object_that_is_not_an_item_keeps_its_position() {
    use cadmpeg_ir::design::container::Rollback;
    // The ordered section states no last feature, so the synchronous section
    // states the omitted direct-edit feature. The other ordered section states
    // its link entry.
    for last in [0, 13] {
        let ordered = NavigatorSection { last, ..ORDERED };
        let result = decode(sectioned(&[ordered, SYNCHRONOUS, FLAT], 0));
        let (_, rollback) = timeline(&result);
        assert_eq!(rollback, Some(&Rollback::Before(feature(10))), "{last}");
        assert!(messages(&result, "feature.rollback-unread").is_empty());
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

    let with_assumed_empty = decode(profile_doc(
        7,
        8,
        &[line, crate::test_support::Member2d::AssumedEmpty],
    ));
    assert_eq!(with_assumed_empty.ir().design.sketches.len(), 1);
    assert!(!messages(&with_assumed_empty, "sketch.empty-member-assumed").is_empty());
    let empty_notes = messages(&with_assumed_empty, code);
    assert_eq!(empty_notes.len(), 1);
    assert!(empty_notes[0].contains("PARASOLID/SKETCH.P_B"));
    assert!(empty_notes[0].contains("PARASOLID/DESIGNREGIONS.P_B"));
}
